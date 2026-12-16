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
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Keyboard
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SportsEsports
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material.icons.rounded.UnfoldLess
import androidx.compose.material.icons.rounded.UnfoldMore
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import uniffi.telekin_core.FfiHostFeatureState
import uniffi.telekin_core.FfiSessionState
import uniffi.telekin_core.FfiSessionStats
import java.util.Locale

private val HUD_SURFACE_BG = Color(0xCC0F172A)
private val HUD_BORDER = Color(0x3DFFFFFF)

@Composable
fun SessionHud(
    hostName: String,
    sessionState: FfiSessionState,
    stats: FfiSessionStats?,
    featureState: FfiHostFeatureState?,
    qualitySummary: String = "",
    renderedFps: Int,
    videoSize: Pair<Int, Int>,
    keyboardOpen: Boolean,
    keymapOpen: Boolean,
    onOpenDrawer: () -> Unit,
    onToggleKeyboard: () -> Unit,
    onToggleKeymap: () -> Unit,
    onRequestKeyframe: () -> Unit,
    onDisconnect: () -> Unit,
    modifier: Modifier = Modifier,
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

    Column(
        modifier = modifier,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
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
                // Telemetry trigger pill (taps toggle live diagnostics popover)
                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .clickable {
                            if (minimized) {
                                minimized = false
                            } else {
                                diagnosticsOpen = !diagnosticsOpen
                            }
                        }
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(healthColor),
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
                            imageVector = if (diagnosticsOpen) {
                                Icons.Rounded.ExpandLess
                            } else {
                                Icons.Rounded.ExpandMore
                            },
                            contentDescription = "展开诊断信息",
                            tint = Color(0xFF94A3B8),
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }

                if (!minimized) {
                    HudDivider()
                    HudActionButton(
                        icon = Icons.Rounded.Tune,
                        contentDescription = "操作与画质抽屉",
                        active = false,
                        onClick = {
                            diagnosticsOpen = false
                            onOpenDrawer()
                        },
                    )
                    HudActionButton(
                        icon = Icons.Rounded.Keyboard,
                        contentDescription = "PC 虚拟键盘",
                        active = keyboardOpen,
                        onClick = onToggleKeyboard,
                    )
                    HudActionButton(
                        icon = Icons.Rounded.SportsEsports,
                        contentDescription = "虚拟键位映射",
                        active = keymapOpen,
                        onClick = onToggleKeymap,
                    )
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

        // Live Diagnostics Popover
        AnimatedVisibility(visible = diagnosticsOpen && !minimized) {
            Surface(
                modifier = Modifier
                    .padding(top = 6.dp)
                    .widthIn(min = 290.dp, max = 360.dp),
                shape = RoundedCornerShape(14.dp),
                color = Color(0xE80F172A),
                border = BorderStroke(1.dp, HUD_BORDER),
                shadowElevation = 6.dp,
            ) {
                Column(
                    modifier = Modifier.padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = hostName,
                            style = MaterialTheme.typography.titleMedium,
                            color = Color.White,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Text(
                            text = featureState?.activeTransport?.ifBlank { "WebRTC" } ?: "WebRTC",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.accentPrimary,
                        )
                    }
                    HorizontalDivider(color = Color(0x28FFFFFF))

                    val streamRes = if (stats != null && stats.videoWidth > 0u) {
                        "${stats.videoWidth}×${stats.videoHeight}"
                    } else if (videoSize.first > 0) {
                        "${videoSize.first}×${videoSize.second}"
                    } else {
                        "--"
                    }
                    DiagRow("分辨率", streamRes)
                    DiagRow(
                        "渲染 / 采集 / 编码 FPS",
                        "$effectiveFps / ${formatOneDecimal(stats?.captureFps)} / ${formatOneDecimal(stats?.encodeFps)}",
                    )
                    DiagRow(
                        "实时码率 / 丢包",
                        "${stats?.bitrateKbps ?: 0u} kbps · ${stats?.packetsLost ?: 0u} 包",
                    )
                    DiagRow(
                        "延迟 / 链路",
                        "${rttMs?.let { "${it}ms" } ?: "--"} · ${stats?.icePath?.ifBlank { "--" } ?: "--"}",
                    )
                    DiagRow("编码器", stats?.encoder?.ifBlank { "--" } ?: "--")
                    DiagRow(
                        "音频通道",
                        if (stats?.audioActive == true) "活跃 (48kHz Stereo)" else "静音 / 未启用",
                    )

                    featureState?.let { feat ->
                        if (!feat.primaryGpu.isNullOrBlank()) {
                            DiagRow("主机 GPU", feat.primaryGpu.orEmpty())
                        }
                        if (!feat.capturePixelFormat.isNullOrBlank()) {
                            DiagRow("采集像素格式", feat.capturePixelFormat.orEmpty())
                        }
                        if (!feat.inputBackend.isNullOrBlank()) {
                            DiagRow("输入注入", feat.inputBackend.orEmpty())
                        }
                    }

                    Spacer(modifier = Modifier.height(2.dp))
                    OutlinedButton(
                        onClick = onRequestKeyframe,
                        shape = RoundedCornerShape(10.dp),
                        border = BorderStroke(1.dp, Color(0x44FFFFFF)),
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(34.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Refresh,
                            contentDescription = null,
                            tint = Color.White,
                            modifier = Modifier.size(15.dp),
                        )
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(
                            text = "手动请求关键帧 (IDR)",
                            style = MaterialTheme.typography.labelSmall,
                            color = Color.White,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun HudDivider() {
    Box(
        modifier = Modifier
            .width(1.dp)
            .height(18.dp)
            .background(Color(0x33FFFFFF)),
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
    IconButton(
        onClick = onClick,
        modifier = Modifier
            .size(32.dp)
            .clip(CircleShape)
            .background(
                if (active) tokens.accentPrimary.copy(alpha = 0.24f) else Color.Transparent,
            ),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tintOverride ?: if (active) tokens.accentPrimary else Color.White,
            modifier = Modifier.size(18.dp),
        )
    }
}

@Composable
private fun DiagRow(label: String, value: String) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = Color(0xFF94A3B8),
        )
        Spacer(modifier = Modifier.width(8.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.Medium,
            color = Color.White,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

private fun formatIcePathBadge(raw: String?): String {
    val value = raw?.trim()?.lowercase(Locale.ROOT).orEmpty()
    return when {
        value.isEmpty() -> ""
        value.contains("relay") || value.contains("turn") -> "RELAY"
        value.contains("host") || value.contains("lan") -> "LAN"
        value.contains("srflx") || value.contains("prflx") || value.contains("p2p") -> "P2P"
        else -> value.take(6).uppercase(Locale.ROOT)
    }
}

private fun formatOneDecimal(value: Float?): String {
    if (value == null || !value.isFinite()) return "--"
    return String.format(Locale.US, "%.1f", value)
}
