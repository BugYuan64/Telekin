package com.bugyuan64.telekin.ui.settings

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Logout
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.BuildConfig
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.ui.session.StreamQualityControls
import com.bugyuan64.telekin.ui.theme.TelekinTheme

@Composable
fun SettingsScreen(
    coreBridge: CoreBridge,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val user by coreBridge.user.collectAsState()
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val deviceCodecSummary by coreBridge.deviceCodecSummary.collectAsState()
    val streamClampNotice by coreBridge.streamClampNotice.collectAsState()
    val currentNetworkKind by coreBridge.currentNetworkKind.collectAsState()
    val deviceIdDisplay by coreBridge.deviceIdDisplay.collectAsState()
    val secureStorageAvailable by coreBridge.secureStorageAvailable.collectAsState()

    var serverUrlDraft by rememberSaveable(prefs.signalingWsUrl) {
        mutableStateOf(prefs.signalingWsUrl)
    }
    var savedHint by remember { mutableStateOf<String?>(null) }
    var serverError by remember { mutableStateOf<String?>(null) }
    var showLogoutDialog by remember { mutableStateOf(false) }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .statusBarsPadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Text(
            text = "设置",
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.Bold,
            color = tokens.textPrimary,
        )

        // Account Card
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = tokens.surface,
            border = BorderStroke(1.dp, tokens.borderSubtle),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val initial = (user?.displayName?.firstOrNull()
                    ?: user?.email?.firstOrNull()
                    ?: 'T').uppercaseChar().toString()
                Box(
                    modifier = Modifier
                        .size(44.dp)
                        .clip(CircleShape)
                        .background(tokens.accentPrimary.copy(alpha = 0.16f)),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = initial,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        color = tokens.accentPrimary,
                    )
                }
                Spacer(modifier = Modifier.width(12.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = user?.displayName?.ifBlank { "Telekin 用户" } ?: "未登录",
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.textPrimary,
                    )
                    Text(
                        text = user?.email.orEmpty(),
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.textSecondary,
                    )
                }
                OutlinedButton(
                    onClick = { showLogoutDialog = true },
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(1.dp, tokens.statusDanger.copy(alpha = 0.5f)),
                ) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.Logout,
                        contentDescription = null,
                        tint = tokens.statusDanger,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("退出登录", color = tokens.statusDanger)
                }
            }
        }

        // Signaling Server Card
        SettingsSectionCard(
            icon = Icons.Rounded.Dns,
            title = "信令服务器",
        ) {
            OutlinedTextField(
                value = serverUrlDraft,
                onValueChange = {
                    serverUrlDraft = it
                    savedHint = null
                    serverError = null
                },
                label = { Text("服务器地址 (WSS / HTTPS)") },
                placeholder = { Text(BuildConfig.DEFAULT_SIGNALING_WS_URL) },
                isError = serverError != null,
                supportingText = serverError?.let { err ->
                    {
                        Text(
                            text = err,
                            color = tokens.statusDanger,
                        )
                    }
                },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = savedHint.orEmpty(),
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.statusOk,
                    modifier = Modifier.weight(1f),
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(
                        onClick = {
                            coreBridge.updateSignalingUrl(BuildConfig.DEFAULT_SIGNALING_WS_URL)
                                .onSuccess { normalized ->
                                    serverUrlDraft = normalized
                                    serverError = null
                                    savedHint = "已恢复默认地址"
                                }
                                .onFailure { err ->
                                    savedHint = null
                                    serverError = err.message ?: "默认服务器地址无效"
                                }
                        },
                    ) {
                        Text("恢复默认")
                    }
                    Button(
                        onClick = {
                            coreBridge.updateSignalingUrl(serverUrlDraft)
                                .onSuccess { normalized ->
                                    serverUrlDraft = normalized
                                    serverError = null
                                    savedHint = "已保存并应用"
                                }
                                .onFailure { err ->
                                    savedHint = null
                                    serverError = err.message ?: "服务器地址无效"
                                }
                        },
                        shape = RoundedCornerShape(10.dp),
                    ) {
                        Text("保存")
                    }
                }
            }
        }

        // Appearance Card
        SettingsSectionCard(
            icon = Icons.Rounded.DarkMode,
            title = "外观主题",
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "深色模式",
                        style = MaterialTheme.typography.bodyLarge,
                        color = tokens.textPrimary,
                    )
                    Text(
                        text = "控制中心与设置页采用 Studio Dark 配色",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.textSecondary,
                    )
                }
                Switch(
                    checked = prefs.darkTheme,
                    onCheckedChange = { coreBridge.prefsStore.darkTheme = it },
                )
            }
        }

        // Unified Stream Quality Card
        val defaultNetworkFps = QualityMath.defaultFpsForNetwork(currentNetworkKind)
        SettingsSectionCard(
            icon = Icons.Rounded.Tune,
            title = "默认画质与帧率",
        ) {
            StreamQualityControls(
                coreBridge = coreBridge,
                prefs = prefs,
                summary = deviceCodecSummary,
                clampNotice = streamClampNotice,
            )
            HorizontalDivider(color = tokens.borderSubtle)
            TextButton(
                onClick = { coreBridge.resetStreamDefaults() },
            ) {
                Text("恢复默认（高清 / ${defaultNetworkFps}fps / 自动码率 / H.264）")
            }
        }

        // About Card
        SettingsSectionCard(
            icon = Icons.Rounded.Info,
            title = "关于 Telekin",
        ) {
            InfoRow("版本", "v${BuildConfig.VERSION_NAME} (Native Plan B)")
            InfoRow("本机硬件解码", deviceCodecSummary.displayLabel)
            InfoRow("设备标识", deviceIdDisplay.take(12).ifBlank { "初始化中..." })
            InfoRow(
                "凭据存储",
                if (secureStorageAvailable) "Android Keystore 加密" else "仅内存会话模式",
            )
        }

        Spacer(modifier = Modifier.height(12.dp))
    }

    if (showLogoutDialog) {
        AlertDialog(
            onDismissRequest = { showLogoutDialog = false },
            title = { Text("退出登录") },
            text = { Text("确定要退出当前账号吗？本地令牌将被清除。") },
            confirmButton = {
                Button(
                    onClick = {
                        showLogoutDialog = false
                        coreBridge.logout()
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = tokens.statusDanger),
                ) {
                    Text("确认退出")
                }
            },
            dismissButton = {
                TextButton(onClick = { showLogoutDialog = false }) {
                    Text("取消")
                }
            },
        )
    }
}

@Composable
private fun SettingsSectionCard(
    icon: ImageVector,
    title: String,
    content: @Composable () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = tokens.surface,
        border = BorderStroke(1.dp, tokens.borderSubtle),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.textPrimary,
                )
            }
            content()
        }
    }
}

@Composable
private fun InfoRow(label: String, value: String) {
    val tokens = TelekinTheme.tokens
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.textSecondary,
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium,
            fontWeight = FontWeight.Medium,
            color = tokens.textPrimary,
        )
    }
}
