package com.bugyuan64.telekin.ui.session

import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInteropFilter
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.input.MouseController
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.input.TouchController
import com.bugyuan64.telekin.input.computeContainedVideoRect
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.ui.theme.InkBadge
import com.bugyuan64.telekin.ui.theme.InkButton
import com.bugyuan64.telekin.ui.theme.InkButtonStyle
import com.bugyuan64.telekin.ui.theme.InkCard
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkIconButton
import com.bugyuan64.telekin.ui.theme.InkReveal
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.SquiggleLine
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import com.bugyuan64.telekin.ui.theme.paperDots
import uniffi.telekin_core.FfiSessionState
import java.util.Locale

/**
 * 主页面（竖屏）：顶部实时电脑窗口 + 紧凑状态 + 全屏观看按钮 + 下方触摸板区域。
 *
 * 触摸板底部左右两半分别为中键/右键（按住生效），触摸板内拖动移指针、轻点左键、长按左键拖拽、
 * 双指滚动；所有鼠标操作统一经 [MouseController] 单例发送，与横屏全屏页共用同一套逻辑。
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun MainScreen(
    coreBridge: CoreBridge,
    onEnterFullscreen: () -> Unit,
    onBackHome: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val density = LocalDensity.current
    val view = LocalView.current
    val binding by coreBridge.activeBinding.collectAsState()
    val hostInfo by coreBridge.hostInfo.collectAsState()
    val sessionState by coreBridge.sessionState.collectAsState()
    val sessionDetail by coreBridge.sessionDetail.collectAsState()
    val errorMessage by coreBridge.errorMessage.collectAsState()
    val stats by coreBridge.stats.collectAsState()
    val renderedFps by coreBridge.renderedFps.collectAsState()
    val videoSize by coreBridge.videoSize.collectAsState()
    val streamOpts by coreBridge.currentStreamOptions.collectAsState()
    val consentState by coreBridge.consentState.collectAsState()
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val cursorPosition by MouseController.cursor.collectAsState()
    val pressedButtons by MouseController.visualButtons.collectAsState()
    val cursorShape by coreBridge.cursorShape.collectAsState()
    val cursorAsset by coreBridge.cursorAsset.collectAsState()
    val cursorHidden by coreBridge.cursorHidden.collectAsState()
    val frameReady by coreBridge.frameReady.collectAsState()
    val lastLocalCursorMoveAtMs = remember { mutableLongStateOf(0L) }

    val hostName = binding?.hostName ?: hostInfo?.displayName ?: "Windows 电脑"
    val connected = sessionState == FfiSessionState.CONNECTED
    val pendingConsent = isPendingConsent(sessionState, consentState)
    val connecting = CoreBridge.isSessionActive(sessionState) && !connected
    val inputEnabled = connected && frameReady
    val failed = sessionState.isFailedOrIdle()

    var touchpadSize by remember { mutableStateOf(IntSize.Zero) }
    var previewSize by remember { mutableStateOf(IntSize.Zero) }

    DisposableEffect(coreBridge) {
        val token = MouseController.attach(coreBridge)
        onDispose {
            MouseController.releaseAll()
            MouseController.detach(token)
        }
    }

    val touchController = remember(coreBridge, view) {
        TouchController(
            listener = createTouchActionListener(view, lastLocalCursorMoveAtMs),
            density = density.density,
        )
    }

    DisposableEffect(touchController) {
        onDispose { touchController.reset() }
    }

    RemoteCursorSyncEffect(coreBridge, touchController, lastLocalCursorMoveAtMs)

    val previewVideoBox = remember(previewSize, videoSize) {
        computeContainedVideoRect(
            stageW = previewSize.width.toFloat(),
            stageH = previewSize.height.toFloat(),
            videoW = videoSize.first,
            videoH = videoSize.second,
        )
    }
    // 视频预览按实际主机画幅保持比例，避免非 16:9 桌面被拉伸导致光标映射偏移。
    val previewAspectRatio = if (videoSize.first > 0 && videoSize.second > 0) {
        (videoSize.first.toFloat() / videoSize.second.toFloat()).coerceIn(1.2f, 2.4f)
    } else {
        16f / 9f
    }

    LaunchedEffect(prefs, density.density) {
        touchController.density = density.density
        touchController.sensitivity = prefs.pointerSensitivity
        touchController.wheelSpeed = prefs.wheelSpeed
        touchController.naturalScroll = prefs.naturalScroll
        touchController.adaptivePointerCurve = prefs.adaptivePointerCurve
        touchController.inertialScroll = prefs.inertialScroll
        touchController.hapticFeedback = prefs.hapticFeedback
    }

    LaunchedEffect(touchpadSize, videoSize) {
        if (touchpadSize.width > 0 && touchpadSize.height > 0) {
            touchController.updateViewportGeometry(
                stageWidth = touchpadSize.width.toFloat(),
                stageHeight = touchpadSize.height.toFloat(),
                videoWidth = videoSize.first.takeIf { it > 0 } ?: 16,
                videoHeight = videoSize.second.takeIf { it > 0 } ?: 9,
            )
        }
    }

    LaunchedEffect(inputEnabled) {
        if (!inputEnabled) {
            touchController.reset()
            MouseController.releaseAll()
        }
    }

    val loadingSeconds = FirstFrameWatchdogEffect(coreBridge, active = connected && !frameReady)


    BackHandler {
        coreBridge.leaveSession()
        onBackHome()
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .paperDots(tokens.textPrimary, alpha = if (tokens.isDark) 0.05f else 0.07f)
            .statusBarsPadding()
            .navigationBarsPadding(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 10.dp, end = 16.dp, top = 8.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            InkIconButton(
                icon = LucideIcons.ArrowLeft,
                contentDescription = "返回首页",
                onClick = {
                    coreBridge.leaveSession()
                    onBackHome()
                },
                bordered = true,
            )
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = hostName,
                    style = MaterialTheme.typography.headlineSmall.copy(fontSize = 22.sp, lineHeight = 26.sp),
                    color = tokens.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = when {
                        connected && !frameReady -> "已连接 · 正在加载画面..."
                        connected -> "已连接 · 下方触摸板可操控鼠标"
                        pendingConsent -> "等待电脑端确认..."
                        connecting -> "正在连接电脑..."
                        else -> "未连接"
                    },
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            InkBadge(
                text = when {
                    connected -> "已连接"
                    connecting -> "连接中"
                    else -> "已断开"
                },
                icon = when {
                    connected -> LucideIcons.CircleCheck
                    connecting -> LucideIcons.LoaderCircle
                    else -> LucideIcons.CircleX
                },
                accent = connected,
            )
        }

        // ===== 上方电脑窗口：仅展示，点击不再进入全屏 =====
        InkReveal(index = 0) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp)
                    .inkSurface(
                        fill = tokens.mediaStageBg,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.4.dp,
                        radius = 20.dp,
                        seed = 4,
                    )
                    .padding(5.dp),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .aspectRatio(previewAspectRatio)
                        .onSizeChanged { previewSize = it }
                        .clip(RoundedCornerShape(14.dp))
                        .background(Color.Black),
                ) {
                    RemoteVideoSurface(coreBridge = coreBridge, modifier = Modifier.fillMaxSize())

                    if (!connected) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(Color(0xE60A0A0A)),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (connecting) {
                                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                                    HandLoadingSpinner(size = 30.dp)
                                    Spacer(modifier = Modifier.height(8.dp))
                                    Text(
                                        text = when {
                                            pendingConsent -> "等待电脑端确认..."
                                            sessionState == FfiSessionState.AUTHENTICATING -> "正在验证设备身份..."
                                            sessionState == FfiSessionState.NEGOTIATING -> "正在建立视频通道..."
                                            else -> "正在连接 $hostName ..."
                                        },
                                        color = Color(0xFFFCFBF9),
                                        style = MaterialTheme.typography.bodySmall,
                                        textAlign = TextAlign.Center,
                                    )
                                    if (!sessionDetail.isNullOrBlank()) {
                                        Spacer(modifier = Modifier.height(2.dp))
                                        Text(
                                            text = sessionDetail.orEmpty(),
                                            color = Color(0xFFB8B1A6),
                                            style = MaterialTheme.typography.labelSmall,
                                            textAlign = TextAlign.Center,
                                            maxLines = 2,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.padding(horizontal = 18.dp),
                                        )
                                    }
                                }
                            } else if (failed) {
                                Column(
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    modifier = Modifier.padding(horizontal = 14.dp),
                                ) {
                                    InkIcon(
                                        icon = LucideIcons.TriangleExclamationPoint,
                                        contentDescription = null,
                                        tint = tokens.accentPrimary,
                                        size = 24.dp,
                                    )
                                    Spacer(modifier = Modifier.height(4.dp))
                                    Text(
                                        text = "无法显示电脑窗口",
                                        color = Color(0xFFFCFBF9),
                                        style = MaterialTheme.typography.titleMedium,
                                    )
                                    Spacer(modifier = Modifier.height(2.dp))
                                    Text(
                                        text = sessionDetail ?: errorMessage ?: "连接已断开，请重试或返回首页。",
                                        color = Color(0xFFB8B1A6),
                                        style = MaterialTheme.typography.labelSmall,
                                        textAlign = TextAlign.Center,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Spacer(modifier = Modifier.height(8.dp))
                                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        InkButton(
                                            text = "返回首页",
                                            onClick = {
                                                coreBridge.leaveSession()
                                                onBackHome()
                                            },
                                            icon = LucideIcons.ArrowLeft,
                                            style = InkButtonStyle.Secondary,
                                            seed = 11,
                                        )
                                        InkButton(
                                            text = "重试连接",
                                            onClick = { coreBridge.retryLastConnection() },
                                            icon = LucideIcons.RefreshCw,
                                            seed = 12,
                                        )
                                    }
                                }
                            }
                        }
                    } else if (!frameReady) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .background(Color(0xCC0A0A0A)),
                            contentAlignment = Alignment.Center,
                        ) {
                            FrameLoadingOverlay(
                                compact = true,
                                showCard = false,
                                darkBackground = true,
                                detail = frameLoadingDetail(errorMessage, loadingSeconds),
                            )
                        }
                    }

                    if (connected && frameReady && previewSize.width > 0 && previewSize.height > 0) {
                        RemoteCursorOverlay(
                            cursorPosition = cursorPosition,
                            videoBox = previewVideoBox,
                            stageWidthPx = previewSize.width.toFloat(),
                            stageHeightPx = previewSize.height.toFloat(),
                            videoSize = videoSize,
                            cursorShape = cursorShape,
                            cursorAsset = cursorAsset,
                            cursorHidden = cursorHidden,
                            pressedButtons = pressedButtons,
                            density = density,
                            modifier = Modifier.align(Alignment.TopStart),
                        )
                    }
                }
            }
        }

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .padding(horizontal = 16.dp, vertical = 6.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (!errorMessage.isNullOrBlank() && !failed) {
                InkCard(
                    seed = 21,
                    color = tokens.elevated,
                    borderWidth = 1.8.dp,
                    contentPadding = PaddingValues(start = 10.dp, end = 4.dp, top = 5.dp, bottom = 5.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        InkIcon(
                            icon = LucideIcons.CircleExclamationPoint,
                            contentDescription = null,
                            tint = tokens.accentPrimary,
                            size = 15.dp,
                        )
                        Text(
                            text = errorMessage.orEmpty(),
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.textPrimary,
                            modifier = Modifier.weight(1f),
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        InkIconButton(
                            icon = LucideIcons.X,
                            contentDescription = "关闭错误提示",
                            onClick = { coreBridge.clearError() },
                            tint = tokens.textSecondary,
                            size = 28.dp,
                        )
                    }
                }
            }

            // ===== 紧凑实时状态 =====
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                InkIcon(
                    icon = LucideIcons.Activity,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    size = 15.dp,
                )
                Text(
                    text = "实时状态",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = tokens.textPrimary,
                )
                Spacer(modifier = Modifier.width(2.dp))
                SquiggleLine(
                    modifier = Modifier
                        .width(46.dp)
                        .height(5.dp),
                    color = tokens.accentPrimary,
                    strokeWidth = 1.8.dp,
                    animate = false,
                )
            }
            InkCard(
                seed = 32,
                modifier = Modifier.fillMaxWidth(),
                contentPadding = PaddingValues(8.dp),
                radius = 18.dp,
                borderWidth = 1.9.dp,
            ) {
                val fpsDisplay = QualityMath.resolveFpsDisplay(
                    captureFps = stats?.captureFps,
                    encodeFps = stats?.encodeFps,
                    targetFps = streamOpts.fps.toInt(),
                )
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        CompactStatCell(
                            icon = LucideIcons.Activity,
                            label = "网络 RTT",
                            value = stats?.rttMs?.let { "${it}ms" } ?: "--",
                            modifier = Modifier.weight(1f),
                        )
                        CompactStatCell(
                            icon = LucideIcons.Zap,
                            label = fpsDisplay.label,
                            value = "${renderedFps}/${fpsDisplay.denominator} FPS",
                            modifier = Modifier.weight(1f),
                        )
                        CompactStatCell(
                            icon = LucideIcons.Monitor,
                            label = "分辨率",
                            value = if (videoSize.first > 0) "${videoSize.first}×${videoSize.second}" else "--",
                            modifier = Modifier.weight(1f),
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        CompactStatCell(
                            icon = LucideIcons.SlidersHorizontal,
                            label = "画质",
                            value = buildString {
                                append(qualityTierLabel(streamOpts.qualityTier))
                                append(" · ")
                                append("${streamOpts.fps.toInt()}fps")
                            },
                            modifier = Modifier.weight(1f),
                        )
                        CompactStatCell(
                            icon = LucideIcons.Signal,
                            label = "实测码率",
                            value = stats?.let {
                                String.format(Locale.US, "%.1f Mbps", it.bitrateKbps.toInt() / 1000.0)
                            } ?: String.format(Locale.US, "%.1f Mbps", streamOpts.bitrateKbps.toInt() / 1000.0),
                            modifier = Modifier.weight(1f),
                        )
                        CompactStatCell(
                            icon = LucideIcons.Network,
                            label = "码流",
                            value = formatIcePathLabel(stats?.icePath, emptyText = "--"),
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }

            InkButton(
                text = "手机全屏横屏观看",
                onClick = onEnterFullscreen,
                enabled = connected,
                icon = LucideIcons.Maximize2,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(46.dp),
                seed = 41,
            )

            // ===== 竖屏触摸板区域 =====
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .heightIn(min = 120.dp)
                    .alpha(if (inputEnabled) 1f else 0.55f)
                    .inkSurface(
                        fill = tokens.surface,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.4.dp,
                        radius = 22.dp,
                        seed = 61,
                    ),
            ) {
                Column(modifier = Modifier.fillMaxSize()) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .weight(1f)
                            .onSizeChanged { touchpadSize = it }
                            .pointerInteropFilter { event ->
                                if (inputEnabled) touchController.onTouchEvent(event) else true
                            },
                    ) {
                        Canvas(modifier = Modifier.fillMaxSize()) {
                            if (inputEnabled) {
                                val x = cursorPosition.x * size.width
                                val y = cursorPosition.y * size.height
                                val r = 5.5.dp.toPx()
                                val pressed = pressedButtons.isNotEmpty()
                                drawCircle(color = Color(0xFFFCFBF9), radius = r + 1.6.dp.toPx(), center = Offset(x, y))
                                drawCircle(
                                    color = Color(0xFF1E90FF),
                                    radius = r,
                                    center = Offset(x, y),
                                )
                                drawCircle(
                                    color = Color(0xFF0A0A0A),
                                    radius = r,
                                    center = Offset(x, y),
                                    style = Stroke(width = 1.8.dp.toPx()),
                                )
                                if (pressed) {
                                    drawCircle(
                                        color = Color(0xFF1E90FF),
                                        radius = r + 4.5.dp.toPx(),
                                        center = Offset(x, y),
                                        style = Stroke(width = 2.dp.toPx()),
                                    )
                                }
                            }
                        }
                        Column(
                            modifier = Modifier
                                .align(Alignment.TopCenter)
                                .padding(top = 10.dp, start = 12.dp, end = 12.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                text = when {
                                    !connected -> "连接后可在此使用触摸板"
                                    !frameReady -> "正在加载画面"
                                    else -> "触摸板"
                                },
                                style = MaterialTheme.typography.labelMedium,
                                fontWeight = FontWeight.SemiBold,
                                color = tokens.textSecondary,
                            )
                            if (connected) {
                                Text(
                                    text = if (!frameReady) {
                                        "画面出现前键鼠操作暂不可用"
                                    } else {
                                        "拖动移指针 · 轻点左键 · 长按拖拽 · 双指滚动"
                                    },
                                    style = MaterialTheme.typography.labelSmall,
                                    color = tokens.textSecondary.copy(alpha = 0.72f),
                                    textAlign = TextAlign.Center,
                                )
                            }
                        }
                    }
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(2.dp)
                            .background(tokens.textPrimary.copy(alpha = 0.22f)),
                    )
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(46.dp),
                    ) {
                        TouchpadMouseButton(
                            label = "中键",
                            icon = LucideIcons.Mouse,
                            button = PointerButton.MIDDLE,
                            enabled = inputEnabled,
                            modifier = Modifier.weight(1f),
                        )
                        Box(
                            modifier = Modifier
                                .width(2.dp)
                                .fillMaxHeight()
                                .background(tokens.textPrimary.copy(alpha = 0.22f)),
                        )
                        TouchpadMouseButton(
                            label = "右键",
                            icon = LucideIcons.MouseRight,
                            button = PointerButton.RIGHT,
                            enabled = inputEnabled,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                InkButton(
                    text = "重新连接",
                    onClick = { coreBridge.retryLastConnection() },
                    enabled = !connecting,
                    icon = LucideIcons.RefreshCw,
                    style = InkButtonStyle.Secondary,
                    modifier = Modifier.weight(1f),
                    seed = 51,
                )
                InkButton(
                    text = "断开并返回",
                    onClick = {
                        coreBridge.leaveSession()
                        onBackHome()
                    },
                    icon = LucideIcons.PhoneOff,
                    style = InkButtonStyle.Secondary,
                    modifier = Modifier.weight(1f),
                    seed = 52,
                )
            }
        }
    }
}

@Composable
private fun TouchpadMouseButton(
    label: String,
    icon: ImageVector,
    button: PointerButton,
    enabled: Boolean,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val view = LocalView.current
    val visualButtons by MouseController.visualButtons.collectAsState()
    val pressed = button in visualButtons
    val holdModifier = rememberMouseHoldModifier(
        button = button,
        enabled = enabled,
        onButton = { btn, down ->
            val cur = MouseController.currentCursor
            MouseController.button(btn, down, cur.x, cur.y)
        },
    )
    val fill by animateColorAsState(
        targetValue = if (pressed) tokens.accentPrimary else Color.Transparent,
        animationSpec = tween(durationMillis = 110, easing = FastOutSlowInEasing),
        label = "touchpad-btn-fill",
    )
    val fg by animateColorAsState(
        targetValue = if (pressed) tokens.accentForeground else tokens.textPrimary,
        animationSpec = tween(durationMillis = 110, easing = FastOutSlowInEasing),
        label = "touchpad-btn-fg",
    )
    Box(
        modifier = modifier
            .fillMaxHeight()
            .then(holdModifier)
            .background(fill),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            InkIcon(
                icon = if (pressed) LucideIcons.MousePointerClick else icon,
                contentDescription = null,
                tint = fg,
                size = 16.dp,
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.Bold,
                color = fg,
            )
        }
    }
}

@Composable
private fun CompactStatCell(
    icon: ImageVector,
    label: String,
    value: String,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    Column(
        modifier = modifier
            .inkSurface(
                fill = tokens.elevated,
                borderColor = tokens.textPrimary.copy(alpha = 0.75f),
                borderWidth = 1.5.dp,
                radius = 11.dp,
                seed = label.hashCode(),
                wobble = 0.6.dp,
            )
            .padding(horizontal = 7.dp, vertical = 5.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            InkIcon(
                icon = icon,
                contentDescription = null,
                tint = tokens.textSecondary,
                size = 11.dp,
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall.copy(fontSize = 10.sp, lineHeight = 12.sp),
                color = tokens.textSecondary,
                maxLines = 1,
            )
        }
        Text(
            text = value,
            style = MaterialTheme.typography.labelMedium.copy(fontSize = 12.sp, lineHeight = 15.sp),
            fontWeight = FontWeight.Bold,
            color = tokens.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
