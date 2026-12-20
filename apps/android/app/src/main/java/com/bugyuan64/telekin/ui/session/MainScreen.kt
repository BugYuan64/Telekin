package com.bugyuan64.telekin.ui.session

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.ui.theme.InkBadge
import com.bugyuan64.telekin.ui.theme.InkButton
import com.bugyuan64.telekin.ui.theme.InkButtonStyle
import com.bugyuan64.telekin.ui.theme.InkCard
import com.bugyuan64.telekin.ui.theme.InkDivider
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkIconButton
import com.bugyuan64.telekin.ui.theme.InkReveal
import com.bugyuan64.telekin.ui.theme.InkTitle
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.SquiggleLine
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import com.bugyuan64.telekin.ui.theme.paperDots
import uniffi.telekin_core.FfiConsentStatus
import uniffi.telekin_core.FfiQualityTier
import uniffi.telekin_core.FfiSessionState
import java.util.Locale

/**
 * 主页面：顶部显示电脑窗口（视频实时画面），点击窗口或按钮进入手机全屏横屏观看。
 *
 * 手绘墨线极简风：纸面 + 粗墨线卡片 + 唯一亮蓝强调，保持 RemoteVideoSurface 渲染不变。
 */
@Composable
fun MainScreen(
    coreBridge: CoreBridge,
    onEnterFullscreen: () -> Unit,
    onBackHome: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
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

    val hostName = binding?.hostName ?: hostInfo?.displayName ?: "Windows 电脑"
    val connected = sessionState == FfiSessionState.CONNECTED
    val pendingConsent = sessionState == FfiSessionState.PENDING_CONSENT ||
        consentState?.status == FfiConsentStatus.PENDING
    val connecting = CoreBridge.isSessionActive(sessionState) && !connected
    val failed = sessionState == FfiSessionState.FAILED ||
        sessionState == FfiSessionState.CLOSED ||
        sessionState == FfiSessionState.IDLE

    BackHandler {
        coreBridge.leaveSession()
        onBackHome()
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .paperDots(tokens.textPrimary, alpha = if (tokens.isDark) 0.05f else 0.07f),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 10.dp, end = 16.dp, top = 12.dp, bottom = 6.dp),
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
                    style = MaterialTheme.typography.headlineSmall,
                    color = tokens.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = when {
                        connected -> "已连接 · 点击电脑窗口全屏横屏观看"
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

        // ===== 主页面上方：电脑窗口 =====
        InkReveal(index = 0) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp)
                    .inkSurface(
                        fill = tokens.mediaStageBg,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.6.dp,
                        radius = 22.dp,
                        seed = 4,
                    )
                    .padding(6.dp),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .aspectRatio(16f / 9f)
                        .clip(RoundedCornerShape(15.dp))
                        .background(Color.Black)
                        .clickable(enabled = connected) { onEnterFullscreen() },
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
                                    HandSpinner()
                                    Spacer(modifier = Modifier.height(12.dp))
                                    Text(
                                        text = when {
                                            pendingConsent -> "等待电脑端确认..."
                                            sessionState == FfiSessionState.AUTHENTICATING -> "正在验证设备身份..."
                                            sessionState == FfiSessionState.NEGOTIATING -> "正在建立视频通道..."
                                            else -> "正在连接 $hostName ..."
                                        },
                                        color = Color(0xFFFCFBF9),
                                        style = MaterialTheme.typography.bodyMedium,
                                        textAlign = TextAlign.Center,
                                    )
                                    if (!sessionDetail.isNullOrBlank()) {
                                        Spacer(modifier = Modifier.height(4.dp))
                                        Text(
                                            text = sessionDetail.orEmpty(),
                                            color = Color(0xFFB8B1A6),
                                            style = MaterialTheme.typography.labelSmall,
                                            textAlign = TextAlign.Center,
                                            modifier = Modifier.padding(horizontal = 24.dp),
                                        )
                                    }
                                }
                            } else if (failed) {
                                Column(
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    modifier = Modifier.padding(horizontal = 18.dp),
                                ) {
                                    InkIcon(
                                        icon = LucideIcons.TriangleExclamationPoint,
                                        contentDescription = null,
                                        tint = tokens.accentPrimary,
                                        size = 30.dp,
                                    )
                                    Spacer(modifier = Modifier.height(8.dp))
                                    Text(
                                        text = "无法显示电脑窗口",
                                        color = Color(0xFFFCFBF9),
                                        style = MaterialTheme.typography.titleMedium,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                    Spacer(modifier = Modifier.height(6.dp))
                                    Text(
                                        text = sessionDetail ?: errorMessage ?: "连接已断开，请重试或返回首页。",
                                        color = Color(0xFFB8B1A6),
                                        style = MaterialTheme.typography.bodySmall,
                                        textAlign = TextAlign.Center,
                                    )
                                    Spacer(modifier = Modifier.height(14.dp))
                                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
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
                    } else {
                        InkBadge(
                            text = "全屏横屏观看",
                            icon = LucideIcons.Maximize2,
                            accent = true,
                            modifier = Modifier
                                .align(Alignment.BottomEnd)
                                .padding(10.dp),
                        )
                    }
                }
            }
        }

        // ===== 下方信息与操作 =====
        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (!errorMessage.isNullOrBlank() && !failed) {
                InkReveal(index = 1) {
                    InkCard(
                        seed = 21,
                        color = tokens.elevated,
                        borderWidth = 2.dp,
                        contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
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
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.textPrimary,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }

            InkReveal(index = 1) {
                InkTitle(
                    text = "实时状态",
                    icon = LucideIcons.Activity,
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            InkReveal(index = 2) {
                InkCard(
                    seed = 32,
                    modifier = Modifier.fillMaxWidth(),
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(14.dp),
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            StatCell(
                                icon = LucideIcons.Activity,
                                label = "延迟",
                                value = stats?.rttMs?.let { "${it}ms" } ?: "--",
                                modifier = Modifier.weight(1f),
                            )
                            StatCell(
                                icon = LucideIcons.Zap,
                                label = "帧率",
                                value = "${if (renderedFps > 0) renderedFps else (stats?.videoFps?.toInt() ?: 0)} FPS",
                                modifier = Modifier.weight(1f),
                            )
                            StatCell(
                                icon = LucideIcons.Monitor,
                                label = "分辨率",
                                value = if (videoSize.first > 0) "${videoSize.first}×${videoSize.second}" else "--",
                                modifier = Modifier.weight(1f),
                            )
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            StatCell(
                                icon = LucideIcons.SlidersHorizontal,
                                label = "画质",
                                value = buildString {
                                    append(qualityTierLabel(streamOpts.qualityTier))
                                    append(" · ")
                                    append("${streamOpts.fps.toInt()}fps")
                                },
                                modifier = Modifier.weight(1f),
                            )
                            StatCell(
                                icon = LucideIcons.Signal,
                                label = "码率",
                                value = String.format(Locale.US, "%.1f Mbps", streamOpts.bitrateKbps.toInt() / 1000.0),
                                modifier = Modifier.weight(1f),
                            )
                            StatCell(
                                icon = LucideIcons.Network,
                                label = "码流",
                                value = stats?.icePath?.uppercase(Locale.ROOT)?.ifBlank { "--" } ?: "--",
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }

            InkReveal(index = 3) {
                InkButton(
                    text = "手机全屏横屏观看",
                    onClick = onEnterFullscreen,
                    enabled = connected,
                    icon = LucideIcons.Maximize2,
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(52.dp),
                    seed = 41,
                )
            }

            InkReveal(index = 4) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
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

            InkReveal(index = 5) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    SquiggleLine(
                        modifier = Modifier
                            .fillMaxWidth(0.28f)
                            .height(6.dp),
                        color = tokens.accentPrimary,
                    )
                    Text(
                        text = if (connected) {
                            "提示：点击上方电脑窗口即可进入全屏横屏观看；全屏后可使用触控手势、虚拟鼠标键、PC 键盘，并在控制中心调整画质、编解码、帧率、显示器、传输文件、隐私屏与内置/外部 Agent 操控。"
                        } else if (pendingConsent) {
                            "扫码绑定后首次连接需要在 Windows 端点击允许本次或始终信任；确认后自动进入主页面。"
                        } else {
                            "正在建立电脑画面窗口；连接成功后上方将实时显示电脑桌面。"
                        },
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.textSecondary,
                    )
                    InkDivider(color = tokens.textPrimary.copy(alpha = 0.16f))
                }
            }
        }
    }
}

@Composable
private fun HandSpinner(modifier: Modifier = Modifier) {
    val tokens = TelekinTheme.tokens
    val transition = rememberInfiniteTransition(label = "hand-spinner")
    val angle by transition.animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1100, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "hand-spinner-angle",
    )
    Canvas(modifier = modifier.size(34.dp)) {
        val stroke = Stroke(width = 2.8.dp.toPx(), cap = StrokeCap.Round)
        drawCircle(
            color = tokens.accentPrimary.copy(alpha = 0.25f),
            style = stroke,
        )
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
private fun StatCell(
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
                borderColor = tokens.textPrimary.copy(alpha = 0.85f),
                borderWidth = 1.7.dp,
                radius = 14.dp,
                seed = label.hashCode(),
                wobble = 0.7.dp,
            )
            .padding(horizontal = 9.dp, vertical = 8.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            InkIcon(
                icon = icon,
                contentDescription = null,
                tint = tokens.textSecondary,
                size = 12.dp,
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
                maxLines = 1,
            )
        }
        Spacer(modifier = Modifier.height(2.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium,
            fontWeight = FontWeight.SemiBold,
            color = tokens.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

internal fun qualityTierLabel(tier: FfiQualityTier?): String = when (tier) {
    FfiQualityTier.SMOOTH -> "流畅"
    FfiQualityTier.HD -> "高清"
    FfiQualityTier.QHD -> "超清"
    FfiQualityTier.NATIVE -> "原画"
    null -> "高清"
}
