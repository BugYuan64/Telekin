package com.bugyuan64.telekin.ui.session

import android.os.Build
import android.os.SystemClock
import android.view.HapticFeedbackConstants
import android.view.Surface as AndroidSurface
import android.view.SurfaceHolder
import android.view.SurfaceView
import java.util.concurrent.atomic.AtomicReference
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Bolt
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.HourglassTop
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.ZoomOutMap
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInteropFilter
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.core.toPref
import com.bugyuan64.telekin.input.HapticCue
import com.bugyuan64.telekin.input.KeyMappingMouseButton
import com.bugyuan64.telekin.input.NormalizedPoint
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.input.TouchActionListener
import com.bugyuan64.telekin.input.TouchController
import com.bugyuan64.telekin.input.computeContainedVideoRect
import com.bugyuan64.telekin.input.computeMobileCursorDp
import com.bugyuan64.telekin.ui.overlay.FloatingMouseOverlay
import com.bugyuan64.telekin.ui.overlay.KeymapOverlay
import com.bugyuan64.telekin.ui.overlay.PcKeyboardOverlay
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import uniffi.telekin_core.FfiCursorShape
import uniffi.telekin_core.FfiMouseButton
import uniffi.telekin_core.FfiSessionState
import java.util.Locale

private val CURSOR_FILL_COLOR = Color(0xFFD8FF2E)
private val CURSOR_STROKE_COLOR = Color(0xFF111827)

@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun SessionScreen(
    coreBridge: CoreBridge,
    onSuppressHardwareKeyboardChanged: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val density = LocalDensity.current
    val view = LocalView.current

    val sessionState by coreBridge.sessionState.collectAsState()
    val sessionHostId by coreBridge.sessionHostId.collectAsState()
    val sessionDetail by coreBridge.sessionDetail.collectAsState()
    val consentState by coreBridge.consentState.collectAsState()
    val hosts by coreBridge.hosts.collectAsState()
    val stats by coreBridge.stats.collectAsState()
    val featureState by coreBridge.featureState.collectAsState()
    val renderedFps by coreBridge.renderedFps.collectAsState()
    val videoSize by coreBridge.videoSize.collectAsState()
    val runningMacroName by coreBridge.runningMacroName.collectAsState()
    val errorMessage by coreBridge.errorMessage.collectAsState()
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val streamOpts by coreBridge.currentStreamOptions.collectAsState()

    val hostName = remember(hosts, sessionHostId) {
        hosts.firstOrNull { it.hostId == sessionHostId }?.displayName
            ?.takeIf { it.isNotBlank() }
            ?: sessionHostId
            ?: "远程主机"
    }

    var stageSize by remember { mutableStateOf(IntSize.Zero) }
    var drawerOpen by rememberSaveable { mutableStateOf(false) }
    var keyboardOpen by rememberSaveable { mutableStateOf(false) }
    var keymapVisible by rememberSaveable { mutableStateOf(false) }
    var floatingMouseVisible by rememberSaveable { mutableStateOf(false) }
    var showDisconnectDialog by remember { mutableStateOf(false) }

    // Hot-path graphicsLayer-only state holders: read ONLY inside graphicsLayer lambdas
    // so pointer drags, pinches, and remote cursor updates trigger zero Compose recompositions.
    val cursorPositionState = remember { mutableStateOf(NormalizedPoint(0.5f, 0.5f)) }
    val cursorHiddenState = remember { mutableStateOf(coreBridge.cursorHidden.value) }
    val zoomState = remember { mutableFloatStateOf(1f) }
    val panXState = remember { mutableFloatStateOf(0f) }
    val panYState = remember { mutableFloatStateOf(0f) }
    val lastLocalCursorMoveAtMs = remember { mutableLongStateOf(0L) }

    val isZoomed by remember {
        derivedStateOf { zoomState.floatValue > TouchController.ZOOM_PAN_THRESHOLD }
    }

    val touchController = remember(coreBridge, view) {
        TouchController(
            listener = object : TouchActionListener {
                override fun onCursorMoved(position: NormalizedPoint) {
                    cursorPositionState.value = position
                    lastLocalCursorMoveAtMs.longValue = SystemClock.elapsedRealtime()
                }

                override fun onPointerMove(x: Float, y: Float) {
                    coreBridge.sendPointerMove(x.toDouble(), y.toDouble())
                }

                override fun onMouseButton(
                    button: PointerButton,
                    pressed: Boolean,
                    x: Float,
                    y: Float,
                ) {
                    coreBridge.sendMouseButton(
                        button = button.toFfi(),
                        pressed = pressed,
                        x = x.toDouble(),
                        y = y.toDouble(),
                    )
                }

                override fun onMouseWheel(deltaX: Float, deltaY: Float) {
                    coreBridge.sendMouseWheel(deltaX.toDouble(), deltaY.toDouble())
                }

                override fun onViewportTransformChanged(zoom: Float, panX: Float, panY: Float) {
                    zoomState.floatValue = zoom
                    panXState.floatValue = panX
                    panYState.floatValue = panY
                }

                override fun onHaptic(cue: HapticCue) {
                    val constant = when (cue) {
                        HapticCue.TAP -> HapticFeedbackConstants.CLOCK_TICK
                        HapticCue.LONG_PRESS_RIGHT_CLICK -> HapticFeedbackConstants.LONG_PRESS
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

    // Keep TouchController settings synchronized with PrefsStore.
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

    // Keep TouchController viewport geometry synchronized with measured stage and decoded video size.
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

    val boundSurfaceRef = remember { AtomicReference<AndroidSurface?>(null) }

    // Sync remote cursor updates gently when user is not actively moving locally.
    DisposableEffect(coreBridge, touchController) {
        coreBridge.onRemoteCursorCallback = { remote ->
            val hidden = !remote.visible || remote.shape == FfiCursorShape.HIDDEN
            if (cursorHiddenState.value != hidden) {
                cursorHiddenState.value = hidden
            }
            val now = SystemClock.elapsedRealtime()
            if (now - lastLocalCursorMoveAtMs.longValue > REMOTE_CURSOR_SYNC_IDLE_MS) {
                touchController.syncCursorFromRemote(remote.x.toFloat(), remote.y.toFloat())
            }
        }
        onDispose {
            coreBridge.onRemoteCursorCallback = null
            touchController.reset()
            boundSurfaceRef.getAndSet(null)?.let { surface ->
                coreBridge.videoDecoder.detachSurface(surface)
            }
            onSuppressHardwareKeyboardChanged(false)
        }
    }

    LaunchedEffect(drawerOpen, keyboardOpen) {
        onSuppressHardwareKeyboardChanged(drawerOpen || keyboardOpen)
    }

    BackHandler {
        when {
            drawerOpen -> drawerOpen = false
            keyboardOpen -> keyboardOpen = false
            sessionState == FfiSessionState.FAILED -> coreBridge.dismissSession()
            sessionState == FfiSessionState.CONNECTING ||
                sessionState == FfiSessionState.PENDING_CONSENT ||
                sessionState == FfiSessionState.NEGOTIATING -> coreBridge.cancelConnect()

            else -> showDisconnectDialog = true
        }
    }

    val videoWidthDp = with(density) { videoBox.width.coerceAtLeast(1f).toDp() }
    val videoHeightDp = with(density) { videoBox.height.coerceAtLeast(1f).toDp() }
    val (cursorWidthDp, cursorHeightDp) = remember(videoHeightDp) {
        computeMobileCursorDp(videoHeightDp.value)
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.mediaStageBg)
            .clipToBounds()
            .onSizeChanged { stageSize = it },
    ) {
        // Aspect-ratio-preserving native SurfaceView wired directly to MediaCodec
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
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { ctx ->
                    SurfaceView(ctx).apply {
                        holder.addCallback(
                            object : SurfaceHolder.Callback {
                                override fun surfaceCreated(holder: SurfaceHolder) {
                                    boundSurfaceRef.set(holder.surface)
                                    coreBridge.videoDecoder.attachSurface(holder.surface)
                                }

                                override fun surfaceChanged(
                                    holder: SurfaceHolder,
                                    format: Int,
                                    width: Int,
                                    height: Int,
                                ) {
                                    if (holder.surface.isValid) {
                                        boundSurfaceRef.set(holder.surface)
                                        coreBridge.videoDecoder.attachSurface(holder.surface)
                                    }
                                }

                                override fun surfaceDestroyed(holder: SurfaceHolder) {
                                    boundSurfaceRef.compareAndSet(holder.surface, null)
                                    coreBridge.videoDecoder.detachSurface(holder.surface)
                                }
                            },
                        )
                    }
                },
            )
        }

        // Full-stage native MotionEvent touch capture layer (Immersive & Trackpad only)
        if (sessionState == FfiSessionState.CONNECTED) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .pointerInteropFilter { motionEvent ->
                        touchController.onTouchEvent(motionEvent)
                    },
            )
        }

        // Zero-recomposition local virtual cursor arrow
        if (sessionState == FfiSessionState.CONNECTED &&
            stageSize.width > 0 &&
            stageSize.height > 0
        ) {
            VirtualCursorArrow(
                widthDp = cursorWidthDp,
                heightDp = cursorHeightDp,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .graphicsLayer {
                        alpha = if (cursorHiddenState.value) 0f else 1f
                        val pos = cursorPositionState.value
                        val z = zoomState.floatValue
                        val px = panXState.floatValue
                        val py = panYState.floatValue
                        val stageW = stageSize.width.toFloat()
                        val stageH = stageSize.height.toFloat()
                        val rawX = videoBox.left + pos.x * videoBox.width
                        val rawY = videoBox.top + pos.y * videoBox.height
                        translationX = (rawX - stageW * 0.5f) * z + stageW * 0.5f + px
                        translationY = (rawY - stageH * 0.5f) * z + stageH * 0.5f + py
                    },
            )
        }

        // Virtual Keymap Overlay (buttons, 8-way joysticks, radial wheels, multi-profile editor)
        if (sessionState == FfiSessionState.CONNECTED && keymapVisible) {
            KeymapOverlay(
                profiles = prefs.keyMappingProfiles,
                activeProfileId = prefs.activeKeyMappingProfileId,
                opacity = prefs.keyMappingOpacity,
                namedShortcuts = prefs.namedShortcuts,
                onKeyEvent = { code, pressed -> coreBridge.sendKey(code, pressed) },
                onShortcut = { codes -> coreBridge.sendShortcut(codes) },
                onMouseButton = { button, pressed ->
                    val cur = cursorPositionState.value
                    coreBridge.sendMouseButton(
                        button = button.toFfi(),
                        pressed = pressed,
                        x = cur.x.toDouble(),
                        y = cur.y.toDouble(),
                    )
                },
                onRunMacro = { macroId -> coreBridge.triggerNamedShortcutById(macroId) },
                onUpdateProfile = { coreBridge.prefsStore.updateKeyMappingProfile(it) },
                onSelectProfile = { coreBridge.prefsStore.activeKeyMappingProfileId = it },
                onOpacityChange = { coreBridge.prefsStore.keyMappingOpacity = it },
                onRestoreDefaults = { coreBridge.prefsStore.restoreDefaultKeyMappingProfiles() },
                onImportProfile = { coreBridge.prefsStore.importKeyMappingProfile(it) },
                modifier = Modifier.fillMaxSize(),
            )
        }

        // Floating Mouse Buttons + Vertical Scroll Track Overlay
        if (sessionState == FfiSessionState.CONNECTED && floatingMouseVisible) {
            FloatingMouseOverlay(
                onMouseButton = { button, pressed ->
                    val cur = cursorPositionState.value
                    coreBridge.sendMouseButton(
                        button = button.toFfi(),
                        pressed = pressed,
                        x = cur.x.toDouble(),
                        y = cur.y.toDouble(),
                    )
                },
                onScrollVertical = { rawDeltaY ->
                    val direction = if (prefs.naturalScroll) -1f else 1f
                    val scaled = rawDeltaY * prefs.wheelSpeed * direction
                    coreBridge.sendMouseWheel(0.0, scaled.toDouble())
                },
                modifier = Modifier.fillMaxSize(),
            )
        }

        // Top collapsible HUD capsule + Diagnostics popover
        if (sessionState == FfiSessionState.CONNECTED) {
            SessionHud(
                hostName = hostName,
                sessionState = sessionState,
                stats = stats,
                featureState = featureState,
                qualitySummary = run {
                    val tier = streamOpts.qualityTier?.toPref() ?: prefs.qualityTier
                    val effFps = streamOpts.fps.toInt()
                    val effKbps = streamOpts.bitrateKbps.toInt()
                    "${tier.label} · ${effFps}fps · ${String.format(Locale.US, "%.1f", effKbps / 1000.0)}M"
                },
                renderedFps = renderedFps,
                videoSize = videoSize,
                keyboardOpen = keyboardOpen,
                keymapOpen = keymapVisible,
                onOpenDrawer = { drawerOpen = true },
                onToggleKeyboard = { keyboardOpen = !keyboardOpen },
                onToggleKeymap = { keymapVisible = !keymapVisible },
                onRequestKeyframe = { coreBridge.requestKeyframe() },
                onDisconnect = { showDisconnectDialog = true },
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .statusBarsPadding()
                    .padding(top = 8.dp),
            )
        }

        // Top-end floating status pills (Zoom reset & Running Macro stop pill)
        val activeMacroName = runningMacroName?.takeIf { it.isNotBlank() }
        if (sessionState == FfiSessionState.CONNECTED && (isZoomed || activeMacroName != null)) {
            Column(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .statusBarsPadding()
                    .padding(top = 8.dp, end = 12.dp),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (isZoomed) {
                    Surface(
                        modifier = Modifier.clickable { touchController.resetViewportTransform() },
                        shape = RoundedCornerShape(999.dp),
                        color = Color(0xCC111827),
                        border = BorderStroke(1.dp, Color(0x44FFFFFF)),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.ZoomOutMap,
                                contentDescription = "重置缩放",
                                tint = tokens.accentPrimary,
                                modifier = Modifier.size(14.dp),
                            )
                            Text(
                                text = String.format(Locale.US, "%.1fx 重置", zoomState.floatValue),
                                style = MaterialTheme.typography.labelSmall,
                                color = Color.White,
                            )
                        }
                    }
                }

                if (activeMacroName != null) {
                    Surface(
                        shape = RoundedCornerShape(999.dp),
                        color = Color(0xDD111827),
                        border = BorderStroke(1.dp, tokens.statusWarn.copy(alpha = 0.7f)),
                    ) {
                        Row(
                            modifier = Modifier.padding(start = 10.dp, end = 6.dp, top = 5.dp, bottom = 5.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Bolt,
                                contentDescription = null,
                                tint = tokens.statusWarn,
                                modifier = Modifier.size(14.dp),
                            )
                            Text(
                                text = "执行宏: $activeMacroName",
                                style = MaterialTheme.typography.labelSmall,
                                color = Color.White,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.widthIn(max = 160.dp),
                            )
                            Surface(
                                modifier = Modifier.clickable { coreBridge.stopRunningMacro() },
                                shape = RoundedCornerShape(999.dp),
                                color = tokens.statusDanger.copy(alpha = 0.24f),
                                border = BorderStroke(1.dp, tokens.statusDanger.copy(alpha = 0.8f)),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Stop,
                                        contentDescription = "停止宏",
                                        tint = tokens.statusDanger,
                                        modifier = Modifier.size(12.dp),
                                    )
                                    Text(
                                        text = "停止",
                                        style = MaterialTheme.typography.labelSmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = tokens.statusDanger,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }

        // PC Keyboard & IME Direct Input Overlay
        if (sessionState == FfiSessionState.CONNECTED && keyboardOpen) {
            PcKeyboardOverlay(
                onKey = { code, pressed -> coreBridge.sendKey(code, pressed) },
                onSendText = { text -> coreBridge.sendText(text) },
                onReleaseAll = { coreBridge.releaseAllKeys() },
                onClose = { keyboardOpen = false },
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }

        // Modal side drawer (操作 / 画质屏幕 / 剪贴板文件 / 快捷指令)
        if (drawerOpen && sessionState == FfiSessionState.CONNECTED) {
            SessionDrawers(
                coreBridge = coreBridge,
                hostName = hostName,
                floatingMouseVisible = floatingMouseVisible,
                keymapVisible = keymapVisible,
                onToggleFloatingMouse = { floatingMouseVisible = it },
                onToggleKeymap = { keymapVisible = it },
                onDismiss = { drawerOpen = false },
            )
        }

        // Connecting / Pending Consent / Negotiating / Failed StateCard overlays
        if (sessionState != FfiSessionState.CONNECTED) {
            SessionStateOverlayCard(
                sessionState = sessionState,
                hostName = hostName,
                detail = sessionDetail ?: consentState?.reason ?: errorMessage,
                consentHostName = consentState?.hostName,
                onCancel = { coreBridge.cancelConnect() },
                onRetry = { coreBridge.retryLastConnection() },
                onBack = { coreBridge.dismissSession() },
            )
        }
    }

    if (showDisconnectDialog) {
        AlertDialog(
            onDismissRequest = { showDisconnectDialog = false },
            title = { Text("断开远程连接") },
            text = { Text("确定要结束与「$hostName」的远程控制会话吗？") },
            confirmButton = {
                Button(
                    onClick = {
                        showDisconnectDialog = false
                        coreBridge.disconnect()
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = tokens.statusDanger),
                ) {
                    Text("断开连接")
                }
            },
            dismissButton = {
                TextButton(onClick = { showDisconnectDialog = false }) {
                    Text("继续控制")
                }
            },
        )
    }
}

@Composable
private fun VirtualCursorArrow(
    widthDp: Float,
    heightDp: Float,
    modifier: Modifier = Modifier,
) {
    Canvas(modifier = modifier.size(width = widthDp.dp, height = heightDp.dp)) {
        val w = size.width
        val h = size.height
        val arrowPath = Path().apply {
            moveTo(0f, 0f)
            lineTo(0f, h * 0.88f)
            lineTo(w * 0.28f, h * 0.67f)
            lineTo(w * 0.47f, h * 0.98f)
            lineTo(w * 0.65f, h * 0.90f)
            lineTo(w * 0.46f, h * 0.59f)
            lineTo(w * 0.88f, h * 0.57f)
            close()
        }
        drawPath(path = arrowPath, color = CURSOR_FILL_COLOR, style = Fill)
        drawPath(
            path = arrowPath,
            color = CURSOR_STROKE_COLOR,
            style = Stroke(
                width = (h * 0.085f).coerceIn(1.5f, 3.2f),
                cap = StrokeCap.Round,
                join = StrokeJoin.Round,
            ),
        )
    }
}

@Composable
private fun SessionStateOverlayCard(
    sessionState: FfiSessionState,
    hostName: String,
    detail: String?,
    consentHostName: String?,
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
        Surface(
            modifier = Modifier
                .padding(horizontal = 24.dp)
                .widthIn(min = 280.dp, max = 420.dp),
            shape = RoundedCornerShape(18.dp),
            color = tokens.surface,
            border = BorderStroke(1.dp, tokens.borderSubtle),
            shadowElevation = 6.dp,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 24.dp, vertical = 22.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                when (sessionState) {
                    FfiSessionState.PENDING_CONSENT -> {
                        Icon(
                            imageVector = Icons.Rounded.HourglassTop,
                            contentDescription = null,
                            tint = tokens.statusWarn,
                            modifier = Modifier.size(34.dp),
                        )
                        Text(
                            text = "等待对方同意接入",
                            style = MaterialTheme.typography.titleLarge,
                            fontWeight = FontWeight.SemiBold,
                            color = tokens.textPrimary,
                        )
                        Text(
                            text = "已在「${consentHostName?.takeIf { it.isNotBlank() } ?: hostName}」弹出确认提示，请等待主机用户允许。",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.textSecondary,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(modifier = Modifier.height(4.dp))
                        OutlinedButton(onClick = onCancel) {
                            Text("取消申请")
                        }
                    }

                    FfiSessionState.FAILED -> {
                        Icon(
                            imageVector = Icons.Rounded.ErrorOutline,
                            contentDescription = null,
                            tint = tokens.statusDanger,
                            modifier = Modifier.size(36.dp),
                        )
                        Text(
                            text = "连接未能建立",
                            style = MaterialTheme.typography.titleLarge,
                            fontWeight = FontWeight.SemiBold,
                            color = tokens.textPrimary,
                        )
                        Text(
                            text = detail?.takeIf { it.isNotBlank() }
                                ?: "无法与「$hostName」建立媒体会话，请检查网络或主机状态。",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.textSecondary,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(modifier = Modifier.height(4.dp))
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            OutlinedButton(onClick = onBack) {
                                Text("返回设备列表")
                            }
                            Button(
                                onClick = onRetry,
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = tokens.accentPrimary,
                                    contentColor = tokens.accentForeground,
                                ),
                            ) {
                                Text("重试连接")
                            }
                        }
                    }

                    else -> {
                        CircularProgressIndicator(
                            modifier = Modifier.size(32.dp),
                            strokeWidth = 3.dp,
                            color = tokens.accentPrimary,
                        )
                        Text(
                            text = when (sessionState) {
                                FfiSessionState.NEGOTIATING -> "正在协商媒体通道"
                                else -> "正在连接 $hostName"
                            },
                            style = MaterialTheme.typography.titleLarge,
                            fontWeight = FontWeight.SemiBold,
                            color = tokens.textPrimary,
                        )
                        Text(
                            text = detail?.takeIf { it.isNotBlank() }
                                ?: "正在建立低延迟加密通道与硬件解码器...",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.textSecondary,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(modifier = Modifier.height(4.dp))
                        OutlinedButton(onClick = onCancel) {
                            Text("取消连接")
                        }
                    }
                }
            }
        }
    }
}

private fun PointerButton.toFfi(): FfiMouseButton = when (this) {
    PointerButton.LEFT -> FfiMouseButton.LEFT
    PointerButton.RIGHT -> FfiMouseButton.RIGHT
    PointerButton.MIDDLE -> FfiMouseButton.MIDDLE
}

private fun KeyMappingMouseButton.toFfi(): FfiMouseButton = when (this) {
    KeyMappingMouseButton.LEFT -> FfiMouseButton.LEFT
    KeyMappingMouseButton.RIGHT -> FfiMouseButton.RIGHT
    KeyMappingMouseButton.MIDDLE -> FfiMouseButton.MIDDLE
    KeyMappingMouseButton.BACK -> FfiMouseButton.BACK
    KeyMappingMouseButton.FORWARD -> FfiMouseButton.FORWARD
}

private const val REMOTE_CURSOR_SYNC_IDLE_MS = 450L
