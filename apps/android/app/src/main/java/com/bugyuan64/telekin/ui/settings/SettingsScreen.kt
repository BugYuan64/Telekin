package com.bugyuan64.telekin.ui.settings

import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.ui.session.QualityControls
import com.bugyuan64.telekin.ui.theme.InkCard
import com.bugyuan64.telekin.ui.theme.InkDivider
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkReveal
import com.bugyuan64.telekin.ui.theme.InkSwitch
import com.bugyuan64.telekin.ui.theme.InkTitle
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import com.bugyuan64.telekin.ui.theme.paperDots
import java.util.Locale

/** 设置页：默认画质/帧率、触控手感、主题、音频与本机设备身份。 */
@Composable
fun SettingsScreen(
    coreBridge: CoreBridge,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val context = LocalContext.current
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val identity by coreBridge.identity.collectAsState()
    val bindings by coreBridge.bindings.collectAsState()
    val micPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            coreBridge.setMicUplinkEnabled(true)
        } else {
            coreBridge.setMicUplinkEnabled(false)
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .paperDots(tokens.textPrimary, alpha = if (tokens.isDark) 0.05f else 0.07f)
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 18.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            InkTitle(
                text = "设置",
                icon = LucideIcons.Settings,
                modifier = Modifier.fillMaxWidth(),
                underlineWidthFraction = 0.26f,
            )
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = "画质、触控手感、外观与设备身份都只保存在本机。",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }

        InkReveal(index = 0) {
            SettingsCard(title = "默认画质与帧率", icon = LucideIcons.SlidersHorizontal) {
                QualityControls(coreBridge = coreBridge)
            }
        }

        InkReveal(index = 1) {
            SettingsCard(title = "外观", icon = LucideIcons.Palette) {
                SwitchRow(
                    title = "深色主题",
                    subtitle = "墨黑纸面反转，亮蓝强调保持不变",
                    icon = if (prefs.darkTheme) LucideIcons.Moon else LucideIcons.Sun,
                    checked = prefs.darkTheme,
                    onCheckedChange = { coreBridge.prefsStore.darkTheme = it },
                )
            }
        }

        InkReveal(index = 2) {
            SettingsCard(title = "触控与输入", icon = LucideIcons.Touchpad) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .inkSurface(
                            fill = tokens.elevated,
                            borderColor = tokens.textPrimary.copy(alpha = 0.8f),
                            borderWidth = 1.8.dp,
                            radius = 14.dp,
                            seed = 23,
                            wobble = 0.7.dp,
                        )
                        .padding(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(9.dp),
                    verticalAlignment = Alignment.Top,
                ) {
                    InkIcon(
                        icon = LucideIcons.Touchpad,
                        contentDescription = null,
                        tint = tokens.accentPrimary,
                        size = 18.dp,
                    )
                    Text(
                        text = "触控板模式：单指拖动移动指针 · 轻点左键单击 · 长按左键按住（可拖动） · 右下角常驻按钮为右键 / 中键（滚轮按下）",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.textSecondary,
                        modifier = Modifier.weight(1f),
                    )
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
                SwitchRow(
                    title = "全屏串流保持高亮度",
                    subtitle = "避免纯黑舞台触发自适应亮度把画面压暗，退出全屏自动还原",
                    icon = LucideIcons.Sun,
                    checked = prefs.keepScreenBright,
                    onCheckedChange = { coreBridge.prefsStore.keepScreenBright = it },
                )
                if (prefs.keepScreenBright) {
                    SliderSetting(
                        title = "串流屏幕亮度",
                        value = prefs.screenBrightness,
                        range = 0.3f..1.0f,
                        onChange = { coreBridge.prefsStore.screenBrightness = it },
                    )
                }
                InkDivider(color = tokens.textPrimary.copy(alpha = 0.24f))
                SwitchRow(
                    title = "自然滚动",
                    subtitle = "反向滚动方向",
                    icon = LucideIcons.Mouse,
                    checked = prefs.naturalScroll,
                    onCheckedChange = { coreBridge.prefsStore.naturalScroll = it },
                )
                SwitchRow(
                    title = "自适应指针曲线",
                    subtitle = "慢速精细移动与快速滑动",
                    icon = LucideIcons.Activity,
                    checked = prefs.adaptivePointerCurve,
                    onCheckedChange = { coreBridge.prefsStore.adaptivePointerCurve = it },
                )
                SwitchRow(
                    title = "惯性滚动",
                    subtitle = "双指滑动松手继续滚动",
                    icon = LucideIcons.ScrollText,
                    checked = prefs.inertialScroll,
                    onCheckedChange = { coreBridge.prefsStore.inertialScroll = it },
                )
                SwitchRow(
                    title = "触觉反馈",
                    subtitle = "点击/长按轻微震动",
                    icon = LucideIcons.Zap,
                    checked = prefs.hapticFeedback,
                    onCheckedChange = { coreBridge.prefsStore.hapticFeedback = it },
                )
                SwitchRow(
                    title = "接收远端声音",
                    subtitle = "48kHz 立体声 Opus 低延迟音频",
                    icon = if (prefs.audioEnabled) LucideIcons.Volume2 else LucideIcons.VolumeX,
                    checked = prefs.audioEnabled,
                    onCheckedChange = { coreBridge.setSessionAudioEnabled(it) },
                )
                SwitchRow(
                    title = "语音降噪 / AEC",
                    subtitle = "开启语音降噪与动态限幅（非真 AEC）",
                    icon = if (prefs.voiceAec) LucideIcons.Mic else LucideIcons.MicOff,
                    checked = prefs.voiceAec,
                    onCheckedChange = { coreBridge.setSessionVoiceAec(it) },
                )
                SwitchRow(
                    title = "麦克风上行",
                    subtitle = if (prefs.micUplinkEnabled) {
                        "手机麦克风 16kHz 单声道实时发送到电脑播放"
                    } else {
                        "授权麦克风后把手机声音实时发送到电脑"
                    },
                    icon = if (prefs.micUplinkEnabled) LucideIcons.Mic else LucideIcons.MicOff,
                    checked = prefs.micUplinkEnabled,
                    onCheckedChange = { enabled ->
                        if (enabled && !coreBridge.hasMicPermission()) {
                            micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                        } else {
                            coreBridge.setMicUplinkEnabled(enabled)
                        }
                    },
                )
            }
        }

        InkReveal(index = 3) {
            SettingsCard(title = "已绑定电脑", icon = LucideIcons.Monitor) {
                Text(
                    text = "绑定关系仅保存在本机（已绑定 ${bindings.size} 台电脑），服务端不保存任何设备或账号信息。",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.textSecondary,
                )
                if (bindings.isNotEmpty()) {
                    InkDivider(color = tokens.textPrimary.copy(alpha = 0.2f))
                }
                bindings.forEach { binding ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        InkIcon(
                            icon = LucideIcons.Laptop,
                            contentDescription = null,
                            tint = tokens.accentPrimary,
                            size = 19.dp,
                        )
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = binding.hostName,
                                style = MaterialTheme.typography.bodyMedium,
                                fontWeight = FontWeight.SemiBold,
                                color = tokens.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = binding.hostId,
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.textSecondary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = "指纹 ${binding.hostFingerprint.ifBlank { "--" }}",
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.textSecondary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }

        InkReveal(index = 4) {
            SettingsCard(title = "本机设备身份", icon = LucideIcons.ShieldCheck) {
                InfoRow("控制端 ID", identity?.controllerId ?: "--")
                InkDivider(color = tokens.textPrimary.copy(alpha = 0.14f))
                InfoRow("设备名称", identity?.controllerName ?: "--")
                InkDivider(color = tokens.textPrimary.copy(alpha = 0.14f))
                InfoRow("公钥指纹", identity?.fingerprint?.ifBlank { "--" } ?: "--")
                InkDivider(color = tokens.textPrimary.copy(alpha = 0.14f))
                InfoRow("加密存储", if (coreBridge.pairingStore.isEncrypted) "Android Keystore 已启用" else "仅内存（加密存储不可用）")
            }
        }

        InkReveal(index = 5) {
            SettingsCard(title = "关于", icon = LucideIcons.Info) {
                InfoRow("应用", "Telekin Android")
                InkDivider(color = tokens.textPrimary.copy(alpha = 0.14f))
                InfoRow("协议版本", "v3（二维码配对 / 设备签名鉴权 / Agent 三方控制权）")
                InkDivider(color = tokens.textPrimary.copy(alpha = 0.14f))
                Text(
                    text = "Telekin 远程控制安卓端：扫码绑定 Windows 电脑，主页面顶部实时显示电脑窗口（仅展示，点击下方按钮进入全屏横屏控制）；首帧到达前禁用键鼠输入并显示加载状态；控制中心保留完整画质/编解码/帧率、显示器、剪贴板/文件、隐私屏/SAS 与内置/外部 Agent 操控面板。",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.textSecondary,
                )
            }
        }

        Spacer(modifier = Modifier.height(8.dp))
    }
}

@Composable
private fun SettingsCard(
    title: String,
    icon: ImageVector,
    content: @Composable () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    InkCard(
        modifier = Modifier.fillMaxWidth(),
        seed = title.hashCode(),
        contentPadding = PaddingValues(16.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            InkIcon(
                icon = icon,
                contentDescription = null,
                tint = tokens.accentPrimary,
                size = 20.dp,
            )
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.Bold,
                color = tokens.textPrimary,
            )
        }
        Spacer(modifier = Modifier.height(12.dp))
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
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
    icon: ImageVector? = null,
) {
    val tokens = TelekinTheme.tokens
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (icon != null) {
            InkIcon(
                icon = icon,
                contentDescription = null,
                tint = if (checked) tokens.accentPrimary else tokens.textSecondary,
                size = 18.dp,
            )
        }
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.SemiBold,
                color = tokens.textPrimary,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }
        Box(
            modifier = Modifier.width(58.dp),
            contentAlignment = Alignment.CenterEnd,
        ) {
            InkSwitch(checked = checked, onCheckedChange = onCheckedChange)
        }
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
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.SemiBold,
                color = tokens.textPrimary,
                modifier = Modifier.weight(1f),
            )
            Text(
                text = String.format(Locale.US, "%.2f", value),
                style = MaterialTheme.typography.labelSmall,
                color = tokens.accentPrimary,
            )
        }
        Slider(
            value = value,
            onValueChange = onChange,
            valueRange = range,
            colors = SliderDefaults.colors(
                thumbColor = tokens.accentPrimary,
                activeTrackColor = tokens.accentPrimary,
                inactiveTrackColor = tokens.textPrimary.copy(alpha = 0.16f),
                activeTickColor = Color.Transparent,
                inactiveTickColor = Color.Transparent,
            ),
        )
    }
}

@Composable
private fun InfoRow(label: String, value: String) {
    val tokens = TelekinTheme.tokens
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodySmall,
            color = tokens.textSecondary,
        )
        Spacer(modifier = Modifier.width(10.dp))
        Text(
            text = value,
            style = MaterialTheme.typography.bodySmall,
            color = tokens.textPrimary,
            modifier = Modifier.weight(1f),
            textAlign = TextAlign.End,
        )
    }
}
