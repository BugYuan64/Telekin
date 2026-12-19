package com.bugyuan64.telekin.ui.session

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.FullscreenExit
import androidx.compose.material.icons.rounded.Keyboard
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SmartToy
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material.icons.rounded.UnfoldLess
import androidx.compose.material.icons.rounded.UnfoldMore
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import uniffi.telekin_core.FfiHostFeatureState
import uniffi.telekin_core.FfiSessionState
import uniffi.telekin_core.FfiSessionStats

private val HUD_SURFACE_BG = Color(0xCC0F172A)
private val HUD_BORDER = Color(0x3DFFFFFF)

/** 全屏远程会话顶部悬浮 HUD：统计、画质摘要、诊断、抽屉、Agent 面板、键盘与退出。 */
@Composable
fun SessionHud(
    hostName: String,
    sessionState: FfiSessionState,
    stats: FfiSessionStats?,
    qualitySummary: String = "",
    renderedFps: Int,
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
) {
    val tokens = TelekinTheme.tokens
    var minimized by rememberSaveable { mutableStateOf(false) }
    var diagnosticsOpen by rememberSaveable { mutableStateOf(false) }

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

    Column(modifier = modifier, horizontalAlignment = Alignment.CenterHorizontally) {
        Surface(
            shape = RoundedCornerShape(999.dp),
            color = HUD_SURFACE_BG,
            border = BorderStroke(1.dp, HUD_BORDER),
            shadowElevation = 4.dp,
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .clickable {
                            if (minimized) minimized = false else diagnosticsOpen = !diagnosticsOpen
                        }
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(if (agentActive) tokens.statusWarn else healthColor),
                    )
                    Text(
                        text = rttMs?.let { "${it}ms" } ?: "--ms",
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                        color = Color.White,
                    )
                    Text(
                        text = qualitySummary.ifBlank { "${effectiveFps}fps" },
                        style = MaterialTheme.typography.labelLarge,
                        color = Color(0xFFCBD5E1),
                        maxLines = 1,
                    )
                    if (!minimized && iceBadge.isNotEmpty()) {
                        Surface(
                            shape = RoundedCornerShape(6.dp),
                            color = tokens.accentPrimary.copy(alpha = 0.22f),
                        ) {
                            Text(
                                text = iceBadge,
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.accentPrimary,
                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                            )
                        }
                    }
                    if (!minimized) {
                        Icon(
                            imageVector = if (diagnosticsOpen) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                            contentDescription = "展开诊断信息",
                            tint = Color(0xFF94A3B8),
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }

                if (!minimized) {
                    HudDivider()
                    HudActionButton(Icons.Rounded.Tune, "操作与画质抽屉", false) {
                        diagnosticsOpen = false
                        onOpenDrawer()
                    }
                    HudActionButton(
                        icon = Icons.Rounded.SmartToy,
                        contentDescription = "Agent 操控面板",
                        active = agentActive,
                        onClick = {
                            diagnosticsOpen = false
                            onOpenAgent()
                        },
                    )
                    HudActionButton(Icons.Rounded.Keyboard, "PC 虚拟键盘", keyboardOpen, onClick = onToggleKeyboard)
                    HudActionButton(Icons.Rounded.Refresh, "请求关键帧", false, onClick = onRequestKeyframe)
                    HudActionButton(Icons.Rounded.FullscreenExit, "退出全屏", false, onClick = onExitFullscreen)
                    HudActionButton(
                        icon = Icons.Rounded.CallEnd,
                        contentDescription = "断开连接",
                        active = false,
                        tintOverride = tokens.statusDanger,
                        onClick = onDisconnect,
                    )
                }

                IconButton(
                    onClick = {
                        minimized = !minimized
                        if (minimized) diagnosticsOpen = false
                    },
                    modifier = Modifier.size(30.dp),
                ) {
                    Icon(
                        imageVector = if (minimized) Icons.Rounded.UnfoldMore else Icons.Rounded.UnfoldLess,
                        contentDescription = if (minimized) "展开工具栏" else "收起工具栏",
                        tint = Color(0xFF94A3B8),
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }

        AnimatedVisibility(visible = diagnosticsOpen && !minimized) {
            Surface(
                modifier = Modifier
                    .padding(top = 6.dp)
                    .widthIn(min = 220.dp, max = 360.dp),
                shape = RoundedCornerShape(12.dp),
                color = HUD_SURFACE_BG,
                border = BorderStroke(1.dp, HUD_BORDER),
            ) {
                Column(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    DiagRow("主机", hostName)
                    DiagRow("分辨率", "${videoSize.first}×${videoSize.second}")
                    DiagRow("渲染帧率", "${effectiveFps} FPS")
                    DiagRow("主机采集/编码", "${stats?.captureFps?.toInt() ?: 0} / ${stats?.encodeFps?.toInt() ?: 0} FPS")
                    DiagRow("码率", "${stats?.bitrateKbps?.toInt() ?: 0} kbps")
                    DiagRow("编码器", stats?.encoder?.ifBlank { "--" } ?: "--")
                    DiagRow("ICE 路径", iceBadge.ifBlank { "unknown" })
                    DiagRow("丢包", "${stats?.packetsLost ?: 0}")
                    HorizontalDivider(color = Color(0x26FFFFFF))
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
                        color = Color(0xFF94A3B8),
                    )
                }
            }
        }
    }
}

@Composable
private fun HudDivider() {
    Box(
        modifier = Modifier
            .size(width = 1.dp, height = 16.dp)
            .background(Color(0x26FFFFFF)),
    )
}

@Composable
private fun HudActionButton(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    contentDescription: String,
    active: Boolean,
    tintOverride: Color? = null,
    onClick: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    IconButton(onClick = onClick, modifier = Modifier.size(32.dp)) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tintOverride ?: if (active) tokens.accentPrimary else Color(0xFFE2E8F0),
            modifier = Modifier.size(17.dp),
        )
    }
}

@Composable
private fun DiagRow(label: String, value: String) {
    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(text = label, style = MaterialTheme.typography.labelSmall, color = Color(0xFF94A3B8))
        Spacer(modifier = Modifier.size(12.dp))
        Text(text = value, style = MaterialTheme.typography.labelSmall, color = Color.White)
    }
}

private fun formatIcePathBadge(raw: String?): String {
    return when (raw?.lowercase()) {
        "p2p", "lan" -> "P2P"
        "turn" -> "TURN"
        null, "", "unknown" -> ""
        else -> raw
    }
}
