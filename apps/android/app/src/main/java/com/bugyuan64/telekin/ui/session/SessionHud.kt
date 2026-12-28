package com.bugyuan64.telekin.ui.session

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.ui.theme.InkBadge
import com.bugyuan64.telekin.ui.theme.InkDivider
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkIconButton
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import uniffi.telekin_core.FfiHostFeatureState
import uniffi.telekin_core.FfiSessionState
import uniffi.telekin_core.FfiSessionStats

/** 全屏远程会话顶部悬浮 HUD：纸面墨线胶囊、统计、诊断、抽屉、Agent、键盘与退出。 */
@Composable
fun SessionHud(
    hostName: String,
    sessionState: FfiSessionState,
    stats: FfiSessionStats?,
    qualitySummary: String = "",
    renderedFps: Int,
    connectTiming: String? = null,
    videoSize: Pair<Int, Int>,
    keyboardOpen: Boolean,
    onOpenDrawer: () -> Unit,
    onToggleKeyboard: () -> Unit,
    onRequestKeyframe: () -> Unit,
    onExitFullscreen: () -> Unit,
    onDisconnect: () -> Unit,
    modifier: Modifier = Modifier,
    featureState: FfiHostFeatureState? = null,
    agentActive: Boolean = false,
    onOpenAgent: () -> Unit = {},
    hidden: Boolean = false,
    onToggleHidden: () -> Unit = {},
    onDragBy: (Offset) -> Unit = {},
) {
    val tokens = TelekinTheme.tokens
    var minimized by rememberSaveable { mutableStateOf(false) }
    var diagnosticsOpen by rememberSaveable { mutableStateOf(false) }
    val currentOnDragBy by rememberUpdatedState(onDragBy)
    val dragModifier = Modifier.pointerInput(Unit) {
        detectDragGestures { change, dragAmount ->
            change.consume()
            currentOnDragBy(dragAmount)
        }
    }

    val rttMs = stats?.rttMs?.toInt()
    val effectiveFps = if (renderedFps > 0) renderedFps else (stats?.videoFps?.toInt() ?: 0)
    val iceBadge = formatIcePathBadge(stats?.icePath)
    val healthColor = when {
        sessionState != FfiSessionState.CONNECTED -> tokens.statusWarn
        rttMs == null -> tokens.statusOk
        rttMs <= 45 -> tokens.statusOk
        rttMs <= 110 -> tokens.statusWarn
        else -> tokens.statusDanger
    }

    if (hidden) {
        // 隐藏状态：保留一个可拖动的小胶囊作为恢复入口，避免完全找不到状态栏。
        Row(
            modifier = modifier
                .then(dragModifier)
                .inkSurface(
                    fill = tokens.surface,
                    borderColor = tokens.textPrimary,
                    borderWidth = 2.dp,
                    radius = 16.dp,
                    seed = 6,
                )
                .clickable { onToggleHidden() }
                .padding(horizontal = 10.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(8.dp)
                    .background(if (agentActive) tokens.accentPrimary else healthColor, CircleShape),
            )
            InkIcon(
                icon = LucideIcons.Eye,
                contentDescription = "显示状态栏",
                tint = tokens.textSecondary,
                size = 16.dp,
            )
        }
        return
    }

    Column(
        modifier = modifier.then(dragModifier),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(
            modifier = Modifier
                .inkSurface(
                    fill = tokens.surface,
                    borderColor = tokens.textPrimary,
                    borderWidth = 2.2.dp,
                    radius = 24.dp,
                    seed = 6,
                )
                .padding(horizontal = 8.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            InkIcon(
                icon = LucideIcons.Grip,
                contentDescription = "拖动状态栏",
                tint = tokens.textSecondary.copy(alpha = 0.65f),
                size = 14.dp,
            )
            Row(
                modifier = Modifier
                    .clickable {
                        if (minimized) minimized = false else diagnosticsOpen = !diagnosticsOpen
                    }
                    .padding(horizontal = 6.dp, vertical = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .background(if (agentActive) tokens.accentPrimary else healthColor, CircleShape),
                )
                Text(
                    text = rttMs?.let { "${it}ms" } ?: "--ms",
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.Bold,
                    color = tokens.textPrimary,
                )
                Text(
                    text = qualitySummary.ifBlank { "${effectiveFps}fps" },
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.textPrimary.copy(alpha = 0.82f),
                    maxLines = 1,
                )
                if (!minimized && iceBadge.isNotEmpty()) {
                    InkBadge(text = iceBadge, accent = iceBadge == "TURN")
                }
                if (!minimized) {
                    InkIcon(
                        icon = if (diagnosticsOpen) LucideIcons.ChevronUp else LucideIcons.ChevronDown,
                        contentDescription = "展开诊断信息",
                        tint = tokens.textSecondary,
                        size = 16.dp,
                    )
                }
            }

            if (!minimized) {
                HudDivider()
                HudActionButton(LucideIcons.SlidersHorizontal, "操作与画质抽屉", false) {
                    diagnosticsOpen = false
                    onOpenDrawer()
                }
                HudActionButton(
                    icon = LucideIcons.Bot,
                    contentDescription = "Agent 操控面板",
                    active = agentActive,
                    onClick = {
                        diagnosticsOpen = false
                        onOpenAgent()
                    },
                )
                HudActionButton(LucideIcons.Keyboard, "PC 虚拟键盘", keyboardOpen, onClick = onToggleKeyboard)
                HudActionButton(LucideIcons.RefreshCw, "请求关键帧", false, onClick = onRequestKeyframe)
                HudActionButton(LucideIcons.Minimize2, "退出全屏", false, onClick = onExitFullscreen)
                HudActionButton(
                    icon = LucideIcons.PhoneOff,
                    contentDescription = "断开连接",
                    active = false,
                    tintOverride = tokens.accentPrimary,
                    onClick = onDisconnect,
                )
            }

            InkIconButton(
                icon = if (minimized) LucideIcons.ChevronDown else LucideIcons.ChevronUp,
                contentDescription = if (minimized) "展开工具栏" else "收起工具栏",
                onClick = {
                    minimized = !minimized
                    if (minimized) diagnosticsOpen = false
                },
                tint = tokens.textSecondary,
                size = 32.dp,
            )
            InkIconButton(
                icon = LucideIcons.EyeOff,
                contentDescription = "隐藏状态栏",
                onClick = onToggleHidden,
                tint = tokens.textSecondary,
                size = 32.dp,
            )
        }

        AnimatedVisibility(visible = diagnosticsOpen && !minimized) {
            Column(
                modifier = Modifier
                    .padding(top = 6.dp)
                    .widthIn(min = 220.dp, max = 360.dp)
                    .inkSurface(
                        fill = tokens.surface,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.dp,
                        radius = 18.dp,
                        seed = 14,
                    )
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                DiagRow("主机", hostName)
                DiagRow("分辨率", "${videoSize.first}×${videoSize.second}")
                DiagRow("渲染帧率", "${effectiveFps} FPS")
                DiagRow("目标/流参数", qualitySummary.ifBlank { "--" })
                DiagRow("主机采集/编码", "${stats?.captureFps?.toInt() ?: 0} / ${stats?.encodeFps?.toInt() ?: 0} FPS")
                DiagRow("连接阶段", connectTiming ?: "--")
                DiagRow("码率", "${stats?.bitrateKbps?.toInt() ?: 0} kbps")
                DiagRow("编码器", stats?.encoder?.ifBlank { "--" } ?: "--")
                DiagRow("ICE 路径", iceBadge.ifBlank { "unknown" })
                DiagRow("丢包", "${stats?.packetsLost ?: 0}")
                InkDivider(color = tokens.textPrimary.copy(alpha = 0.2f))
                featureState?.let { feature ->
                    DiagRow("传输通道", feature.activeTransport.ifBlank { "--" })
                    DiagRow("隐私屏", feature.privacyScreen.ifBlank { "off" })
                    feature.capturePixelFormat?.takeIf { it.isNotBlank() }?.let { DiagRow("采集像素", it) }
                    feature.inputBackend?.takeIf { it.isNotBlank() }?.let { DiagRow("输入后端", it) }
                    feature.primaryGpu?.takeIf { it.isNotBlank() }?.let { DiagRow("主 GPU", it) }
                }
                Text(
                    text = "主机音频 ${if (stats?.audioActive == true) "已开启" else "未采集"}",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textSecondary,
                )
            }
        }
    }
}

@Composable
private fun HudDivider() {
    val tokens = TelekinTheme.tokens
    Box(
        modifier = Modifier
            .size(width = 1.dp, height = 18.dp)
            .background(tokens.textPrimary.copy(alpha = 0.22f)),
    )
}

@Composable
private fun HudActionButton(
    icon: ImageVector,
    contentDescription: String,
    active: Boolean,
    tintOverride: Color? = null,
    onClick: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    InkIconButton(
        icon = icon,
        contentDescription = contentDescription,
        onClick = onClick,
        tint = tintOverride ?: if (active) tokens.accentPrimary else tokens.textSecondary,
        size = 32.dp,
    )
}

@Composable
private fun DiagRow(label: String, value: String) {
    val tokens = TelekinTheme.tokens
    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(text = label, style = MaterialTheme.typography.labelSmall, color = tokens.textSecondary)
        Spacer(modifier = Modifier.size(12.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.SemiBold,
            color = tokens.textPrimary,
        )
    }
}

private fun formatIcePathBadge(raw: String?): String {
    return when (raw?.lowercase()) {
        "p2p" -> "P2P"
        "lan" -> "LAN"
        "ipv6" -> "IPv6"
        "relay", "turn" -> "TURN"
        null, "", "unknown" -> ""
        else -> raw
    }
}
