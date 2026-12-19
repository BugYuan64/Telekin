package com.bugyuan64.telekin.ui.session

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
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
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Fullscreen
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import uniffi.telekin_core.FfiConsentStatus
import uniffi.telekin_core.FfiQualityTier
import uniffi.telekin_core.FfiSessionState
import java.util.Locale

/**
 * 主页面：顶部显示电脑窗口（视频实时画面），点击窗口或按钮进入手机全屏横屏观看。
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
            .background(tokens.canvas),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 8.dp, end = 16.dp, top = 10.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = {
                coreBridge.leaveSession()
                onBackHome()
            }) {
                Icon(Icons.Rounded.ArrowBack, contentDescription = "返回首页", tint = tokens.textPrimary)
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = hostName,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.textPrimary,
                    maxLines = 1,
                )
                Text(
                    text = when {
                        connected -> "已连接 · 点击下方电脑窗口可全屏横屏观看"
                        pendingConsent -> "等待电脑端确认..."
                        connecting -> "正在连接电脑..."
                        else -> "未连接"
                    },
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textSecondary,
                    maxLines = 1,
                )
            }
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = when {
                    connected -> tokens.statusOk.copy(alpha = 0.16f)
                    connecting -> tokens.statusWarn.copy(alpha = 0.16f)
                    else -> tokens.statusDanger.copy(alpha = 0.16f)
                },
            ) {
                Text(
                    text = when {
                        connected -> "已连接"
                        connecting -> "连接中"
                        else -> "已断开"
                    },
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                    style = MaterialTheme.typography.labelSmall,
                    color = when {
                        connected -> tokens.statusOk
                        connecting -> tokens.statusWarn
                        else -> tokens.statusDanger
                    },
                )
            }
        }

        // ===== 主页面上方：电脑窗口 =====
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(16f / 9f)
                .background(Color.Black)
                .clickable(enabled = connected) { onEnterFullscreen() },
        ) {
            RemoteVideoSurface(coreBridge = coreBridge, modifier = Modifier.fillMaxSize())

            if (!connected) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(Color(0x99000000)),
                    contentAlignment = Alignment.Center,
                ) {
                    if (connecting) {
                        Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(30.dp),
                                strokeWidth = 3.dp,
                                color = tokens.accentPrimary,
                            )
                            Spacer(modifier = Modifier.height(10.dp))
                            Text(
                                text = when {
                                    pendingConsent -> "等待电脑端确认..."
                                    sessionState == FfiSessionState.AUTHENTICATING -> "正在验证设备身份..."
                                    sessionState == FfiSessionState.NEGOTIATING -> "正在建立视频通道..."
                                    else -> "正在连接 $hostName ..."
                                },
                                color = Color.White,
                                style = MaterialTheme.typography.bodyMedium,
                            )
                            if (!sessionDetail.isNullOrBlank()) {
                                Spacer(modifier = Modifier.height(4.dp))
                                Text(
                                    text = sessionDetail.orEmpty(),
                                    color = Color(0xFFCBD5E1),
                                    style = MaterialTheme.typography.labelSmall,
                                    textAlign = TextAlign.Center,
                                    modifier = Modifier.padding(horizontal = 24.dp),
                                )
                            }
                        }
                    } else if (failed) {
                        Column(
                            horizontalAlignment = Alignment.CenterHorizontally,
                            modifier = Modifier.padding(horizontal = 20.dp),
                        ) {
                            Text(
                                text = "无法显示电脑窗口",
                                color = Color.White,
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Spacer(modifier = Modifier.height(6.dp))
                            Text(
                                text = sessionDetail ?: errorMessage ?: "连接已断开，请重试或返回首页。",
                                color = Color(0xFFCBD5E1),
                                style = MaterialTheme.typography.bodySmall,
                                textAlign = TextAlign.Center,
                            )
                            Spacer(modifier = Modifier.height(12.dp))
                            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                OutlinedButton(onClick = {
                                    coreBridge.leaveSession()
                                    onBackHome()
                                }) { Text("返回首页") }
                                Button(
                                    onClick = { coreBridge.retryLastConnection() },
                                    shape = RoundedCornerShape(10.dp),
                                ) { Text("重试连接") }
                            }
                        }
                    }
                }
            } else {
                Surface(
                    modifier = Modifier
                        .align(Alignment.BottomEnd)
                        .padding(10.dp),
                    shape = RoundedCornerShape(999.dp),
                    color = Color(0xCC0F172A),
                ) {
                    Text(
                        text = "全屏横屏观看",
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                        style = MaterialTheme.typography.labelSmall,
                        color = Color.White,
                    )
                }
            }
        }

        // ===== 下方信息与操作 =====
        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (!errorMessage.isNullOrBlank() && !failed) {
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = tokens.statusDanger.copy(alpha = 0.12f),
                    border = BorderStroke(1.dp, tokens.statusDanger.copy(alpha = 0.4f)),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = errorMessage.orEmpty(),
                        modifier = Modifier.padding(10.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.statusDanger,
                    )
                }
            }

            Surface(
                shape = RoundedCornerShape(14.dp),
                color = tokens.surface,
                border = BorderStroke(1.dp, tokens.borderSubtle),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(
                        text = "实时状态",
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                        color = tokens.textPrimary,
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StatCell("延迟", stats?.rttMs?.let { "${it}ms" } ?: "--", Modifier.weight(1f))
                        StatCell(
                            "帧率",
                            "${if (renderedFps > 0) renderedFps else (stats?.videoFps?.toInt() ?: 0)} FPS",
                            Modifier.weight(1f),
                        )
                        StatCell(
                            "分辨率",
                            if (videoSize.first > 0) "${videoSize.first}×${videoSize.second}" else "--",
                            Modifier.weight(1f),
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StatCell(
                            "画质",
                            buildString {
                                append(qualityTierLabel(streamOpts.qualityTier))
                                append(" · ")
                                append("${streamOpts.fps.toInt()}fps")
                            },
                            Modifier.weight(1f),
                        )
                        StatCell(
                            "码率",
                            String.format(Locale.US, "%.1f Mbps", streamOpts.bitrateKbps.toInt() / 1000.0),
                            Modifier.weight(1f),
                        )
                        StatCell(
                            "码流",
                            stats?.icePath?.uppercase(Locale.ROOT)?.ifBlank { "--" } ?: "--",
                            Modifier.weight(1f),
                        )
                    }
                }
            }

            Button(
                onClick = onEnterFullscreen,
                enabled = connected,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(50.dp),
                shape = RoundedCornerShape(14.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = tokens.accentPrimary,
                    contentColor = tokens.accentForeground,
                ),
            ) {
                Icon(Icons.Rounded.Fullscreen, contentDescription = null, modifier = Modifier.size(20.dp))
                Spacer(modifier = Modifier.width(8.dp))
                Text("手机全屏横屏观看", fontWeight = FontWeight.SemiBold)
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = { coreBridge.retryLastConnection() },
                    enabled = !connecting,
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(17.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("重新连接")
                }
                OutlinedButton(
                    onClick = {
                        coreBridge.leaveSession()
                        onBackHome()
                    },
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Text("断开并返回首页")
                }
            }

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
        }
    }
}

@Composable
private fun StatCell(label: String, value: String, modifier: Modifier = Modifier) {
    val tokens = TelekinTheme.tokens
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(10.dp),
        color = tokens.elevated,
    ) {
        Column(modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp)) {
            Text(text = label, style = MaterialTheme.typography.labelSmall, color = tokens.textSecondary)
            Text(
                text = value,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.SemiBold,
                color = tokens.textPrimary,
                maxLines = 1,
            )
        }
    }
}

internal fun qualityTierLabel(tier: FfiQualityTier?): String = when (tier) {
    FfiQualityTier.SMOOTH -> "流畅"
    FfiQualityTier.HD -> "高清"
    FfiQualityTier.QHD -> "超清"
    FfiQualityTier.NATIVE -> "原画"
    null -> "高清"
}
