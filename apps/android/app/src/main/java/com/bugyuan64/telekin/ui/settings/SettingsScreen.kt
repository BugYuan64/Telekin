package com.bugyuan64.telekin.ui.settings

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.data.MobileTouchMode
import com.bugyuan64.telekin.ui.session.QualityControls
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import java.util.Locale

/** 设置页：默认画质/帧率、触控手感、主题、音频与本机设备身份。 */
@Composable
fun SettingsScreen(
    coreBridge: CoreBridge,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val identity by coreBridge.identity.collectAsState()
    val bindings by coreBridge.bindings.collectAsState()

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Text(
            text = "设置",
            style = MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.Bold,
            color = tokens.textPrimary,
        )

        SettingsCard(title = "默认画质与帧率") {
            QualityControls(coreBridge = coreBridge)
        }

        SettingsCard(title = "外观") {
            SwitchRow(
                title = "深色主题",
                subtitle = "切换深色 / 浅色界面",
                checked = prefs.darkTheme,
                onCheckedChange = { coreBridge.prefsStore.darkTheme = it },
            )
        }

        SettingsCard(title = "触控与输入") {
            Text(
                text = "触控模式",
                style = MaterialTheme.typography.labelLarge,
                color = tokens.textPrimary,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                listOf(
                    MobileTouchMode.IMMERSIVE to "沉浸鼠标",
                    MobileTouchMode.TRACKPAD to "触控板",
                ).forEach { (mode, label) ->
                    val selected = prefs.touchMode == mode
                    Surface(
                        modifier = Modifier
                            .weight(1f)
                            .clickable { coreBridge.prefsStore.touchMode = mode },
                        shape = RoundedCornerShape(10.dp),
                        color = if (selected) tokens.accentPrimary.copy(alpha = 0.14f) else tokens.elevated,
                        border = BorderStroke(1.dp, if (selected) tokens.accentPrimary else tokens.borderSubtle),
                    ) {
                        Text(
                            text = label,
                            modifier = Modifier.padding(vertical = 9.dp),
                            style = MaterialTheme.typography.bodyMedium,
                            color = if (selected) tokens.accentPrimary else tokens.textPrimary,
                            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                        )
                    }
                }
            }
            SliderSetting(
                title = "指针灵敏度",
                value = prefs.pointerSensitivity,
                range = 0.25f..3.0f,
                onChange = { coreBridge.prefsStore.pointerSensitivity = it },
            )
            SliderSetting(
                title = "滚轮速度",
                value = prefs.wheelSpeed,
                range = 0.25f..3.0f,
                onChange = { coreBridge.prefsStore.wheelSpeed = it },
            )
            HorizontalDivider(color = tokens.borderSubtle)
            SwitchRow(
                title = "自然滚动",
                subtitle = "反向滚动方向",
                checked = prefs.naturalScroll,
                onCheckedChange = { coreBridge.prefsStore.naturalScroll = it },
            )
            SwitchRow(
                title = "自适应指针曲线",
                subtitle = "慢速精细移动与快速滑动",
                checked = prefs.adaptivePointerCurve,
                onCheckedChange = { coreBridge.prefsStore.adaptivePointerCurve = it },
            )
            SwitchRow(
                title = "惯性滚动",
                subtitle = "双指滑动松手继续滚动",
                checked = prefs.inertialScroll,
                onCheckedChange = { coreBridge.prefsStore.inertialScroll = it },
            )
            SwitchRow(
                title = "触觉反馈",
                subtitle = "点击/长按轻微震动",
                checked = prefs.hapticFeedback,
                onCheckedChange = { coreBridge.prefsStore.hapticFeedback = it },
            )
            SwitchRow(
                title = "接收远端声音",
                subtitle = "48kHz 立体声 Opus 低延迟音频",
                checked = prefs.audioEnabled,
                onCheckedChange = { coreBridge.setSessionAudioEnabled(it) },
            )
            SwitchRow(
                title = "语音降噪 / AEC",
                subtitle = "开启通信模式回声消除与麦克风协同",
                checked = prefs.voiceAec,
                onCheckedChange = { coreBridge.setSessionVoiceAec(it) },
            )
        }

        SettingsCard(title = "已绑定电脑") {
            Text(
                text = "绑定关系仅保存在本机（已绑定 ${bindings.size} 台电脑），服务端不保存任何设备或账号信息。",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.textSecondary,
            )
            bindings.forEach { binding ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(text = binding.hostName, style = MaterialTheme.typography.bodyMedium, color = tokens.textPrimary)
                        Text(text = binding.hostId, style = MaterialTheme.typography.labelSmall, color = tokens.textSecondary)
                    }
                    Text(
                        text = "指纹 ${binding.hostFingerprint.ifBlank { "--" }}",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.textSecondary,
                    )
                }
            }
        }

        SettingsCard(title = "本机设备身份") {
            InfoRow("控制端 ID", identity?.controllerId ?: "--")
            InfoRow("设备名称", identity?.controllerName ?: "--")
            InfoRow("公钥指纹", identity?.fingerprint?.ifBlank { "--" } ?: "--")
            InfoRow("加密存储", if (coreBridge.pairingStore.isEncrypted) "Android Keystore 已启用" else "仅内存（加密存储不可用）")
        }

        SettingsCard(title = "关于") {
            InfoRow("应用", "Telekin Android")
            InfoRow("协议版本", "v3（二维码配对 / 设备签名鉴权 / Agent 三方控制权）")
            Text(
                text = "Telekin 远程控制安卓端：扫码绑定 Windows 电脑，主页面顶部实时显示电脑窗口，点击即可全屏横屏控制；控制中心保留完整画质/编解码/帧率、显示器、剪贴板/文件、隐私屏/SAS 与内置/外部 Agent 操控面板。",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.textSecondary,
            )
        }
    }
}

@Composable
private fun SettingsCard(
    title: String,
    content: @Composable () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(16.dp),
        color = tokens.surface,
        border = BorderStroke(1.dp, tokens.borderSubtle),
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                color = tokens.textPrimary,
            )
            content()
        }
    }
}

@Composable
private fun SwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(modifier = Modifier.weight(1f)) {
            Text(text = title, style = MaterialTheme.typography.bodyMedium, color = tokens.textPrimary)
            Text(text = subtitle, style = MaterialTheme.typography.labelSmall, color = tokens.textSecondary)
        }
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}

@Composable
private fun SliderSetting(
    title: String,
    value: Float,
    range: ClosedFloatingPointRange<Float>,
    onChange: (Float) -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(text = title, style = MaterialTheme.typography.bodyMedium, color = tokens.textPrimary, modifier = Modifier.weight(1f))
            Text(
                text = String.format(Locale.US, "%.2f", value),
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }
        Slider(value = value, onValueChange = onChange, valueRange = range)
    }
}

@Composable
private fun InfoRow(label: String, value: String) {
    val tokens = TelekinTheme.tokens
    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(text = label, style = MaterialTheme.typography.bodySmall, color = tokens.textSecondary)
        Spacer(modifier = Modifier.width(10.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.bodySmall,
            color = tokens.textPrimary,
            modifier = Modifier.weight(1f),
            textAlign = androidx.compose.ui.text.style.TextAlign.End,
        )
    }
}
