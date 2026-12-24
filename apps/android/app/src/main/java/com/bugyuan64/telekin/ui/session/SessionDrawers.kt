package com.bugyuan64.telekin.ui.session

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.ui.theme.InkBadge
import com.bugyuan64.telekin.ui.theme.InkButton
import com.bugyuan64.telekin.ui.theme.InkButtonStyle
import com.bugyuan64.telekin.ui.theme.InkDivider
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkIconButton
import com.bugyuan64.telekin.ui.theme.InkSwitch
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.SquiggleLine
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import uniffi.telekin_core.FfiAgentStepRecord
import uniffi.telekin_core.FfiAgentTaskReport
import uniffi.telekin_core.FfiFileTransferSnapshot
import uniffi.telekin_core.FfiFileTransferStatus
import uniffi.telekin_core.FfiSessionState
import java.util.Locale
import kotlin.math.roundToInt
import kotlin.math.sin

enum class DrawerTab(val label: String) {
    OPS("操作"),
    DISPLAY("画质/屏幕"),
    CLIPBOARD_FILES("剪贴板/文件"),
    AGENT("Agent"),
}

private fun drawerTabIcon(tab: DrawerTab): ImageVector = when (tab) {
    DrawerTab.OPS -> LucideIcons.MousePointer2
    DrawerTab.DISPLAY -> LucideIcons.SlidersHorizontal
    DrawerTab.CLIPBOARD_FILES -> LucideIcons.Clipboard
    DrawerTab.AGENT -> LucideIcons.Bot
}

/**
 * 全屏会话侧边控制抽屉：触控手感 / 完整画质与屏幕控制（含隐私屏、SAS、音频）/
 * 剪贴板与文件传输 / 内置与外部 Agent 操控面板。
 * 手绘墨线极简风：纸面抽屉 + 粗墨线边 + 亮蓝选中态 + 极简淡入动效。
 */
@Composable
fun SessionDrawers(
    coreBridge: CoreBridge,
    hostName: String,
    floatingMouseVisible: Boolean,
    initialTab: DrawerTab = DrawerTab.OPS,
    onToggleFloatingMouse: (Boolean) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    var activeTab by remember(initialTab) { mutableStateOf(initialTab) }

    Box(modifier = modifier.fillMaxSize()) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(tokens.scrimBackdrop)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = onDismiss,
                ),
        )

        Column(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .fillMaxHeight()
                .fillMaxWidth(0.78f)
                .widthIn(min = 320.dp, max = 480.dp)
                .inkSurface(
                    fill = tokens.surface,
                    borderColor = tokens.textPrimary,
                    borderWidth = 2.6.dp,
                    radius = 24.dp,
                    seed = 4,
                )
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = {},
                )
                .padding(top = 6.dp),
        ) {
            SquiggleLine(
                modifier = Modifier
                    .align(Alignment.CenterHorizontally)
                    .width(54.dp)
                    .height(6.dp),
                color = tokens.textPrimary.copy(alpha = 0.55f),
                strokeWidth = 2.2.dp,
                animate = false,
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                InkIcon(
                    icon = LucideIcons.PanelRight,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    size = 20.dp,
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "控制中心",
                        style = MaterialTheme.typography.headlineSmall.copy(fontSize = 22.sp, lineHeight = 26.sp),
                        color = tokens.textPrimary,
                    )
                    Text(
                        text = hostName,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                InkIconButton(
                    icon = LucideIcons.X,
                    contentDescription = "关闭控制中心",
                    onClick = onDismiss,
                    tint = tokens.textPrimary,
                    bordered = true,
                    size = 40.dp,
                )
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                DrawerTab.entries.forEach { tab ->
                    DrawerTabItem(
                        tab = tab,
                        selected = activeTab == tab,
                        onClick = { activeTab = tab },
                        modifier = Modifier.weight(1f),
                    )
                }
            }
            Spacer(modifier = Modifier.height(8.dp))
            InkDivider(color = tokens.textPrimary.copy(alpha = 0.28f))

            Crossfade(
                targetState = activeTab,
                animationSpec = tween(durationMillis = 160, easing = FastOutSlowInEasing),
                label = "drawer-tab-content",
                modifier = Modifier.fillMaxSize(),
            ) { tab ->
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    when (tab) {
                        DrawerTab.OPS -> OpsTabContent(
                            coreBridge = coreBridge,
                            floatingMouseVisible = floatingMouseVisible,
                            onToggleFloatingMouse = onToggleFloatingMouse,
                        )
                        DrawerTab.DISPLAY -> DisplayTabContent(coreBridge)
                        DrawerTab.CLIPBOARD_FILES -> ClipboardFilesTabContent(coreBridge)
                        DrawerTab.AGENT -> AgentTabContent(coreBridge)
                    }
                }
            }
        }
    }
}

@Composable
private fun DrawerTabItem(
    tab: DrawerTab,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val tint by animateColorAsState(
        targetValue = if (selected) tokens.accentPrimary else tokens.textSecondary,
        animationSpec = tween(durationMillis = 150, easing = FastOutSlowInEasing),
        label = "drawer-tab-tint",
    )
    val scale by animateFloatAsState(
        targetValue = if (selected) 1.05f else 1f,
        animationSpec = tween(durationMillis = 150, easing = FastOutSlowInEasing),
        label = "drawer-tab-scale",
    )
    Column(
        modifier = modifier
            .clickable(role = Role.Tab, onClick = onClick)
            .padding(vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        InkIcon(
            icon = drawerTabIcon(tab),
            contentDescription = tab.label,
            tint = tint,
            size = 17.dp,
            modifier = Modifier.graphicsLayer {
                scaleX = scale
                scaleY = scale
            },
        )
        Spacer(modifier = Modifier.height(3.dp))
        Text(
            text = tab.label,
            style = MaterialTheme.typography.labelSmall.copy(fontSize = 10.sp, lineHeight = 13.sp),
            fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
            color = tint,
            maxLines = 1,
            softWrap = false,
        )
        Spacer(modifier = Modifier.height(2.dp))
        if (selected) {
            SquiggleLine(
                modifier = Modifier
                    .width(24.dp)
                    .height(4.dp),
                color = tokens.accentPrimary,
                strokeWidth = 2.dp,
            )
        } else {
            Spacer(modifier = Modifier.height(4.dp))
        }
    }
}

@Composable
private fun DrawerSectionLabel(
    icon: ImageVector,
    text: String,
) {
    val tokens = TelekinTheme.tokens
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        InkIcon(
            icon = icon,
            contentDescription = null,
            tint = tokens.accentPrimary,
            size = 18.dp,
        )
        Text(
            text = text,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.Bold,
            color = tokens.textPrimary,
        )
    }
}

@Composable
private fun InkHintCard(
    icon: ImageVector,
    text: String,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    Row(
        modifier = modifier
            .fillMaxWidth()
            .inkSurface(
                fill = tokens.elevated,
                borderColor = tokens.textPrimary.copy(alpha = 0.8f),
                borderWidth = 1.8.dp,
                radius = 14.dp,
                seed = text.hashCode(),
                wobble = 0.7.dp,
            )
            .padding(horizontal = 12.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.Top,
    ) {
        InkIcon(
            icon = icon,
            contentDescription = null,
            tint = tokens.accentPrimary,
            size = 16.dp,
        )
        Text(
            text = text,
            style = MaterialTheme.typography.labelSmall,
            color = tokens.textSecondary,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun OpsTabContent(
    coreBridge: CoreBridge,
    floatingMouseVisible: Boolean,
    onToggleFloatingMouse: (Boolean) -> Unit,
) {
    val prefs by coreBridge.prefsStore.state.collectAsState()

    DrawerSectionLabel(icon = LucideIcons.Touchpad, text = "触控板模式")
    InkHintCard(
        icon = LucideIcons.MousePointer2,
        text = "单指拖动移动指针 · 轻点左键单击 · 长按左键按住（可拖动） · 右下角按钮为右键/中键",
    )

    SliderRow("指针灵敏度", prefs.pointerSensitivity, 0.25f..3.0f) {
        coreBridge.prefsStore.pointerSensitivity = it
    }
    SliderRow("滚轮速度", prefs.wheelSpeed, 0.25f..3.0f) {
        coreBridge.prefsStore.wheelSpeed = it
    }
    DrawerSwitchRow(
        title = "自然滚动",
        subtitle = "反向滚动方向",
        checked = prefs.naturalScroll,
        onCheckedChange = { coreBridge.prefsStore.naturalScroll = it },
    )
    DrawerSwitchRow(
        title = "自适应指针曲线",
        subtitle = "慢速精细移动与快速滑动",
        checked = prefs.adaptivePointerCurve,
        onCheckedChange = { coreBridge.prefsStore.adaptivePointerCurve = it },
    )
    DrawerSwitchRow(
        title = "惯性滚动",
        subtitle = "双指滑动松手继续滚动",
        checked = prefs.inertialScroll,
        onCheckedChange = { coreBridge.prefsStore.inertialScroll = it },
    )
    DrawerSwitchRow(
        title = "触觉反馈",
        subtitle = "点击/长按轻微震动",
        checked = prefs.hapticFeedback,
        onCheckedChange = { coreBridge.prefsStore.hapticFeedback = it },
    )
    DrawerSwitchRow(
        title = "悬浮鼠标按键",
        subtitle = "屏幕悬浮 L/M/R 与滚动条",
        checked = floatingMouseVisible,
        onCheckedChange = onToggleFloatingMouse,
    )

    InkHintCard(
        icon = LucideIcons.Hand,
        text = "手势提示：单指拖动移指针 · 轻点左键单击 · 长按左键按住并拖动 · 双指捏合缩放 · 双指滚动 · 三指轻点中键 · 右下角常驻右键/中键按钮",
    )
}

@Composable
private fun DisplayTabContent(coreBridge: CoreBridge) {
    val tokens = TelekinTheme.tokens
    val context = LocalContext.current
    val micPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            coreBridge.setMicUplinkEnabled(true)
        } else {
            coreBridge.setMicUplinkEnabled(false)
        }
    }
    val streamOpts by coreBridge.currentStreamOptions.collectAsState()
    val hostInfo by coreBridge.hostInfo.collectAsState()
    val featureState by coreBridge.featureState.collectAsState()
    val prefs by coreBridge.prefsStore.state.collectAsState()

    QualityControls(coreBridge = coreBridge)

    InkDivider(color = tokens.textPrimary.copy(alpha = 0.24f))

    val monitors = hostInfo?.monitors.orEmpty()
    if (monitors.isNotEmpty()) {
        DrawerSectionLabel(icon = LucideIcons.Monitor, text = "显示器切换 (${monitors.size})")
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            monitors.forEach { mon ->
                val isSelected = streamOpts.monitorIndex == mon.index ||
                    (streamOpts.monitorIndex == null && mon.primary)
                val fill by animateColorAsState(
                    targetValue = if (isSelected) tokens.accentPrimary else tokens.elevated,
                    animationSpec = tween(durationMillis = 150, easing = FastOutSlowInEasing),
                    label = "monitor-fill",
                )
                val contentColor by animateColorAsState(
                    targetValue = if (isSelected) tokens.accentForeground else tokens.textPrimary,
                    animationSpec = tween(durationMillis = 150, easing = FastOutSlowInEasing),
                    label = "monitor-content",
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .inkSurface(
                            fill = fill,
                            borderColor = tokens.textPrimary,
                            borderWidth = if (isSelected) 2.3.dp else 1.8.dp,
                            radius = 14.dp,
                            seed = mon.index.hashCode(),
                            wobble = 0.7.dp,
                        )
                        .clickable(onClick = { coreBridge.selectMonitor(mon.index) })
                        .padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    InkIcon(
                        icon = if (isSelected) LucideIcons.CircleCheck else LucideIcons.Monitor,
                        contentDescription = null,
                        tint = if (isSelected) tokens.accentForeground else tokens.textSecondary,
                        size = 17.dp,
                    )
                    Spacer(modifier = Modifier.width(8.dp))
                    Text(
                        text = "#${mon.index + 1u} ${mon.name.ifBlank { "显示器" }}${if (mon.primary) " (主屏)" else ""}",
                        style = MaterialTheme.typography.bodyMedium,
                        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                        color = contentColor,
                        modifier = Modifier.weight(1f),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = "${mon.width}×${mon.height}",
                        style = MaterialTheme.typography.labelSmall,
                        color = contentColor.copy(alpha = 0.78f),
                    )
                }
            }
        }
        InkDivider(color = tokens.textPrimary.copy(alpha = 0.24f))
    }

    DrawerSwitchRow(
        title = "接收远端声音",
        subtitle = "48kHz 立体声 Opus 低延迟音频",
        checked = prefs.audioEnabled,
        onCheckedChange = { coreBridge.setSessionAudioEnabled(it) },
    )
    DrawerSwitchRow(
        title = "语音降噪 / AEC",
        subtitle = "开启语音降噪与动态限幅（非真 AEC）",
        checked = prefs.voiceAec,
        onCheckedChange = { coreBridge.setSessionVoiceAec(it) },
    )
    DrawerSwitchRow(
        title = "麦克风上行",
        subtitle = if (prefs.micUplinkEnabled) {
            "手机麦克风 16kHz 单声道实时发送到电脑播放"
        } else {
            "授权麦克风后把手机声音实时发送到电脑"
        },
        checked = prefs.micUplinkEnabled,
        onCheckedChange = { enabled ->
            if (enabled && !coreBridge.hasMicPermission()) {
                micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
            } else {
                coreBridge.setMicUplinkEnabled(enabled)
            }
        },
    )
    DrawerSwitchRow(
        title = "静音被控端扬声器",
        subtitle = "远端播放时不外放声音",
        checked = streamOpts.muteHostAudio,
        onCheckedChange = { coreBridge.setSessionMuteHostAudio(it) },
    )

    val privacyActive = featureState?.privacyScreen?.let {
        it.isNotBlank() && !it.equals("off", ignoreCase = true)
    } == true
    val privacySupported = featureState?.privacySupported == true
    DrawerSwitchRow(
        title = "隐私黑屏",
        subtitle = when {
            privacySupported -> "关闭被控端物理显示器画面"
            featureState == null -> "正在读取主机隐私屏能力..."
            else -> "当前主机未启用或不支持隐私黑屏"
        },
        checked = privacyActive,
        enabled = privacySupported,
        onCheckedChange = { coreBridge.setPrivacyScreen(it) },
    )

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        InkButton(
            text = "Ctrl+Alt+Del",
            onClick = { coreBridge.sendSas() },
            enabled = featureState?.sasSupported != false,
            icon = LucideIcons.ShieldCheck,
            style = InkButtonStyle.Secondary,
            modifier = Modifier.weight(1f),
            seed = 51,
        )
        InkButton(
            text = "请求关键帧",
            onClick = { coreBridge.requestKeyframe() },
            icon = LucideIcons.RefreshCw,
            style = InkButtonStyle.Secondary,
            modifier = Modifier.weight(1f),
            seed = 52,
        )
    }

    val featureDetails = buildList {
        featureState?.activeTransport?.takeIf { it.isNotBlank() }?.let { add("传输 $it") }
        featureState?.capturePixelFormat?.takeIf { it.isNotBlank() }?.let { add("采集 $it") }
        featureState?.inputBackend?.takeIf { it.isNotBlank() }?.let { add("输入 $it") }
        featureState?.primaryGpu?.takeIf { it.isNotBlank() }?.let { add("GPU $it") }
    }
    if (featureDetails.isNotEmpty()) {
        InkHintCard(
            icon = LucideIcons.Info,
            text = "主机管线：" + featureDetails.joinToString(" · "),
        )
    }
}

@Composable
private fun ClipboardFilesTabContent(coreBridge: CoreBridge) {
    val tokens = TelekinTheme.tokens
    val context = LocalContext.current
    val remoteClipboard by coreBridge.remoteClipboard.collectAsState()
    val fileTransfers by coreBridge.fileTransfers.collectAsState()

    var outboundText by rememberSaveable { mutableStateOf("") }
    var feedbackHint by remember { mutableStateOf<String?>(null) }

    val filePickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri != null) {
            coreBridge.sendFileFromUri(uri)
            feedbackHint = "已加入文件传输队列"
        }
    }

    DrawerSectionLabel(icon = LucideIcons.Clipboard, text = "远端剪贴板内容")
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .inkSurface(
                fill = tokens.elevated,
                borderColor = tokens.textPrimary,
                borderWidth = 1.9.dp,
                radius = 16.dp,
                seed = 12,
                wobble = 0.8.dp,
            )
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = remoteClipboard.ifBlank { "尚未收到 Windows 剪贴板文本" },
            style = MaterialTheme.typography.bodyMedium,
            color = if (remoteClipboard.isBlank()) tokens.textSecondary else tokens.textPrimary,
            maxLines = 5,
            overflow = TextOverflow.Ellipsis,
        )
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            InkButton(
                text = "复制到本机",
                onClick = {
                    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                    cm?.setPrimaryClip(ClipData.newPlainText("Telekin", remoteClipboard))
                    feedbackHint = "已复制到手机剪贴板"
                },
                enabled = remoteClipboard.isNotEmpty(),
                icon = LucideIcons.Copy,
                style = InkButtonStyle.Secondary,
                seed = 13,
            )
        }
    }

    InkOutlinedField(
        value = outboundText,
        onValueChange = { outboundText = it },
        label = "发送文本到 Windows 剪贴板",
        minLines = 2,
        maxLines = 4,
        modifier = Modifier.fillMaxWidth(),
    )
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        InkButton(
            text = "读取本机",
            onClick = {
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                val clipText = cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString()
                if (!clipText.isNullOrEmpty()) outboundText = clipText
            },
            icon = LucideIcons.Clipboard,
            style = InkButtonStyle.Secondary,
            modifier = Modifier.weight(1f),
            seed = 14,
        )
        InkButton(
            text = "发送剪贴板",
            onClick = {
                if (outboundText.isNotEmpty()) {
                    coreBridge.sendClipboard(outboundText)
                    feedbackHint = "已同步到 Windows 剪贴板"
                }
            },
            enabled = outboundText.isNotEmpty(),
            icon = LucideIcons.Send,
            modifier = Modifier.weight(1f),
            seed = 15,
        )
    }
    if (!feedbackHint.isNullOrBlank()) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            InkIcon(
                icon = LucideIcons.CircleCheck,
                contentDescription = null,
                tint = tokens.accentPrimary,
                size = 15.dp,
            )
            Text(
                text = feedbackHint.orEmpty(),
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textPrimary,
            )
        }
    }

    InkDivider(color = tokens.textPrimary.copy(alpha = 0.24f))

    DrawerSectionLabel(icon = LucideIcons.FolderOpen, text = "文件传输到 Windows")
    InkButton(
        text = "选择本机文件发送",
        onClick = { filePickerLauncher.launch(arrayOf("*/*")) },
        icon = LucideIcons.FileUp,
        modifier = Modifier.fillMaxWidth(),
        seed = 16,
    )

    if (fileTransfers.isEmpty()) {
        InkHintCard(
            icon = LucideIcons.Folder,
            text = "暂无传输任务，发送后的文件将自动保存到 Windows 下载目录。",
        )
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            fileTransfers.forEach { item ->
                FileTransferRow(
                    transfer = item,
                    onCancel = { coreBridge.cancelFileTransfer(item.transferId) },
                )
            }
        }
    }
}

@Composable
private fun FileTransferRow(
    transfer: FfiFileTransferSnapshot,
    onCancel: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    val progress = if (transfer.fileSize > 0u) {
        (transfer.bytesSent.toDouble() / transfer.fileSize.toDouble()).toFloat().coerceIn(0f, 1f)
    } else {
        0f
    }
    val canCancel = transfer.status == FfiFileTransferStatus.OFFERING ||
        transfer.status == FfiFileTransferStatus.TRANSFERRING ||
        transfer.status == FfiFileTransferStatus.PAUSED

    val statusLabel = when (transfer.status) {
        FfiFileTransferStatus.OFFERING -> "准备发送"
        FfiFileTransferStatus.TRANSFERRING -> "${(progress * 100).roundToInt()}%"
        FfiFileTransferStatus.PAUSED -> "已暂停"
        FfiFileTransferStatus.COMPLETED -> "已完成"
        FfiFileTransferStatus.SKIPPED -> "已跳过"
        FfiFileTransferStatus.CANCELLED -> "已取消"
        FfiFileTransferStatus.ERROR -> "失败"
    }
    val statusColor = when (transfer.status) {
        FfiFileTransferStatus.OFFERING,
        FfiFileTransferStatus.TRANSFERRING,
        FfiFileTransferStatus.COMPLETED,
        -> tokens.accentPrimary
        FfiFileTransferStatus.ERROR -> tokens.textPrimary
        else -> tokens.textSecondary
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .inkSurface(
                fill = tokens.elevated,
                borderColor = tokens.textPrimary,
                borderWidth = 1.9.dp,
                radius = 16.dp,
                seed = transfer.fileName.hashCode(),
                wobble = 0.8.dp,
            )
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            InkIcon(
                icon = if (transfer.status == FfiFileTransferStatus.COMPLETED) {
                    LucideIcons.CircleCheck
                } else {
                    LucideIcons.FileText
                },
                contentDescription = null,
                tint = statusColor,
                size = 18.dp,
            )
            Spacer(modifier = Modifier.width(8.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = transfer.fileName,
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "${formatBytes(transfer.bytesSent)} / ${formatBytes(transfer.fileSize)} · $statusLabel",
                    style = MaterialTheme.typography.labelSmall,
                    color = statusColor,
                )
            }
            if (canCancel) {
                InkIconButton(
                    icon = LucideIcons.CircleX,
                    contentDescription = "取消传输",
                    onClick = onCancel,
                    tint = tokens.textPrimary,
                    size = 32.dp,
                )
            }
        }
        if (canCancel) {
            InkProgressBar(
                progress = progress,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (!transfer.error.isNullOrBlank()) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                InkIcon(
                    icon = LucideIcons.CircleExclamationPoint,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    size = 14.dp,
                )
                Text(
                    text = transfer.error.orEmpty(),
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textSecondary,
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AgentTabContent(coreBridge: CoreBridge) {
    val tokens = TelekinTheme.tokens
    val sessionState by coreBridge.sessionState.collectAsState()
    val ownership by coreBridge.ownershipState.collectAsState()
    val agentTask by coreBridge.agentTask.collectAsState()
    val recentTasks by coreBridge.agentRecentTasks.collectAsState()
    val streamOpts by coreBridge.currentStreamOptions.collectAsState()

    var goal by rememberSaveable { mutableStateOf("") }
    var observeMode by rememberSaveable { mutableStateOf("auto") }
    var maxStepsDraft by rememberSaveable { mutableStateOf("12") }
    var dryRun by rememberSaveable { mutableStateOf(false) }
    var apiOverrideOpen by rememberSaveable { mutableStateOf(false) }
    var apiBaseUrl by rememberSaveable { mutableStateOf("") }
    var model by rememberSaveable { mutableStateOf("") }
    // API Key 仅保存在内存组合状态，避免 rememberSaveable 写入系统保存态。
    var apiKey by remember { mutableStateOf("") }
    var formHint by remember { mutableStateOf<String?>(null) }

    val connected = sessionState == FfiSessionState.CONNECTED
    val mode = ownership?.mode ?: "unowned"
    val busy = mode == "builtin_agent" || mode == "external_agent"
    val paused = ownership?.agentPaused == true
    val externalAllowed = (ownership?.externalAgentAllowed == true) && !paused
    val stepLimit = maxStepsDraft.toIntOrNull()
    val canStart = connected && !busy && goal.trim().isNotEmpty() && stepLimit != null && stepLimit in 1..50

    DrawerSectionLabel(icon = LucideIcons.ShieldCheck, text = "控制权与人工接管")
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .inkSurface(
                fill = tokens.elevated,
                borderColor = tokens.textPrimary,
                borderWidth = 1.9.dp,
                radius = 16.dp,
                seed = 21,
                wobble = 0.8.dp,
            )
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            InkBadge(
                text = agentOwnershipLabel(mode),
                icon = when (mode) {
                    "builtin_agent", "external_agent" -> LucideIcons.Bot
                    "human" -> LucideIcons.Hand
                    else -> LucideIcons.CircleDot
                },
                accent = mode == "human" || busy,
            )
            ownership?.let { own ->
                Text(
                    text = "#${own.epoch}",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textSecondary,
                )
            }
        }
        ownership?.activeActor?.takeIf { it.isNotBlank() }?.let { actor ->
            Text(
                text = "操控方 · $actor",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }
        if (busy) {
            InkButton(
                text = "立即接管控制权",
                onClick = { coreBridge.requestHumanTakeover() },
                enabled = connected,
                icon = LucideIcons.Hand,
                modifier = Modifier.fillMaxWidth(),
                seed = 22,
            )
        }
        InkDivider(color = tokens.textPrimary.copy(alpha = 0.22f))
        Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Text(
                text = when {
                    ownership == null -> "正在读取主机控制权"
                    paused -> "人工接管后，外部 MCP 已暂停"
                    externalAllowed -> "外部 MCP 已获准申请控制权"
                    else -> "已禁止外部 MCP 申请控制权"
                },
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
            InkButton(
                text = when {
                    paused -> "恢复外部 MCP 权限"
                    externalAllowed -> "禁止外部 MCP"
                    else -> "允许外部 MCP"
                },
                onClick = { coreBridge.setExternalAgentAllowed(!externalAllowed) },
                enabled = connected && ownership != null,
                icon = LucideIcons.Bot,
                style = InkButtonStyle.Secondary,
                seed = 23,
            )
        }
    }

    DrawerSectionLabel(icon = LucideIcons.Sparkles, text = "派发内置 Agent 任务")
    InkOutlinedField(
        value = goal,
        onValueChange = { goal = it },
        label = "任务目标",
        placeholder = "描述希望 Agent 在远程桌面完成的任务",
        minLines = 3,
        maxLines = 5,
        modifier = Modifier.fillMaxWidth(),
    )
    Text(
        text = "观测模式",
        style = MaterialTheme.typography.bodyMedium,
        fontWeight = FontWeight.SemiBold,
        color = tokens.textPrimary,
    )
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        listOf(
            "auto" to "自动选择",
            "hybrid" to "控件树与视觉",
            "ui_tree_only" to "仅控件树",
            "vision_only" to "仅视觉",
        ).forEach { (value, label) ->
            DrawerChoiceChip(
                label = label,
                selected = observeMode == value,
                onClick = { observeMode = value },
            )
        }
    }
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        InkOutlinedField(
            value = maxStepsDraft,
            onValueChange = { raw -> maxStepsDraft = raw.filter(Char::isDigit).take(2) },
            label = "最大步数 1-50",
            singleLine = true,
            modifier = Modifier.weight(1f),
        )
        Row(
            modifier = Modifier.weight(1f),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = "试运行\n仅观测和规划",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.textPrimary,
                modifier = Modifier.weight(1f),
            )
            InkSwitch(checked = dryRun, onCheckedChange = { dryRun = it })
        }
    }
    InkButton(
        text = if (apiOverrideOpen) "收起 API 设置（可选）" else "展开 API 设置（可选）",
        onClick = { apiOverrideOpen = !apiOverrideOpen },
        icon = if (apiOverrideOpen) LucideIcons.ChevronUp else LucideIcons.ChevronDown,
        style = InkButtonStyle.Ghost,
        modifier = Modifier.fillMaxWidth(),
        seed = 24,
    )
    AnimatedVisibility(
        visible = apiOverrideOpen,
        enter = fadeIn(tween(180)) + expandVertically(tween(200, easing = FastOutSlowInEasing)),
        exit = fadeOut(tween(140)) + shrinkVertically(tween(180, easing = FastOutSlowInEasing)),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            InkOutlinedField(
                value = apiBaseUrl,
                onValueChange = { apiBaseUrl = it },
                label = "Base URL",
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            InkOutlinedField(
                value = model,
                onValueChange = { model = it },
                label = "Model",
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            InkOutlinedField(
                value = apiKey,
                onValueChange = { apiKey = it },
                label = "API Key（不落盘）",
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
    if (busy) {
        InkHintCard(
            icon = LucideIcons.Info,
            text = "人工、内置 Agent 与外部 MCP 同时只能有一方控制桌面。请先接管或等待当前任务结束。",
        )
    }
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        InkButton(
            text = "开始任务",
            onClick = {
                val steps = stepLimit ?: return@InkButton
                formHint = null
                coreBridge.startBuiltinAgent(
                    goal = goal,
                    observeMode = observeMode,
                    maxSteps = steps,
                    dryRun = dryRun,
                    apiBaseUrl = apiBaseUrl,
                    model = model,
                    apiKey = apiKey,
                )
                apiKey = ""
                formHint = "任务请求已发送到主机"
            },
            enabled = canStart,
            icon = LucideIcons.Play,
            modifier = Modifier.weight(1f),
            seed = 25,
        )
        if (mode == "builtin_agent") {
            InkButton(
                text = "取消任务",
                onClick = { coreBridge.cancelBuiltinAgent(ownership?.activeTaskId) },
                enabled = connected,
                icon = LucideIcons.CircleStop,
                style = InkButtonStyle.Secondary,
                modifier = Modifier.weight(1f),
                seed = 26,
            )
        }
    }
    formHint?.let { hint ->
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            InkIcon(
                icon = LucideIcons.CircleCheck,
                contentDescription = null,
                tint = tokens.accentPrimary,
                size = 15.dp,
            )
            Text(
                text = hint,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textPrimary,
            )
        }
    }

    InkDivider(color = tokens.textPrimary.copy(alpha = 0.24f))
    AgentProgressCard(report = agentTask)

    InkDivider(color = tokens.textPrimary.copy(alpha = 0.24f))
    AgentSummaryCard(agentTask = agentTask, recentTasks = recentTasks)

    Text(
        text = "当前显示器：#${(streamOpts.monitorIndex ?: 0u) + 1u}；Agent 观测、文件与控制权状态均实时来自 Windows 主机。",
        style = MaterialTheme.typography.labelSmall,
        color = tokens.textSecondary,
    )
}

@Composable
private fun AgentProgressCard(report: FfiAgentTaskReport?) {
    val tokens = TelekinTheme.tokens
    DrawerSectionLabel(icon = LucideIcons.Bot, text = "任务进度")
    if (report == null) {
        InkHintCard(
            icon = LucideIcons.Info,
            text = "暂无 Agent 任务",
        )
        return
    }
    val progress = report.progressPercent.toInt().coerceIn(0, 100)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .inkSurface(
                fill = tokens.elevated,
                borderColor = tokens.textPrimary,
                borderWidth = 1.9.dp,
                radius = 16.dp,
                seed = 31,
                wobble = 0.8.dp,
            )
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        AgentBadges(report)
        if (report.goal.isNotBlank()) {
            Text(
                text = report.goal,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.textPrimary,
            )
        }
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(
                text = "${report.currentStep} / ${report.maxSteps}",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
            Text(
                text = "$progress%",
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.Bold,
                color = tokens.accentPrimary,
            )
        }
        InkProgressBar(
            progress = progress / 100f,
            modifier = Modifier.fillMaxWidth(),
        )
        if (report.currentPhase.isNotBlank()) {
            Text(
                text = report.currentPhase,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }
        Text(
            text = "控件树 ${report.uiTreeActions} 次 · 视觉 ${report.visionActions} 次",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.textSecondary,
        )
        val steps = report.steps
            .sortedWith(compareBy<FfiAgentStepRecord> { it.timestampMs }.thenBy { it.stepIndex })
            .takeLast(30)
        if (steps.isNotEmpty()) {
            InkDivider(color = tokens.textPrimary.copy(alpha = 0.22f))
            steps.forEach { step ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "${step.stepIndex}",
                        style = MaterialTheme.typography.labelSmall,
                        fontWeight = FontWeight.Bold,
                        color = tokens.accentPrimary,
                        modifier = Modifier.width(20.dp),
                    )
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = step.actionSummary.ifBlank { step.actionKind },
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = tokens.textPrimary,
                        )
                        Text(
                            text = "${agentChannelLabel(step.channel)} · ${agentStepStatusLabel(step.status)}",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.textSecondary,
                        )
                        if (step.detail.isNotBlank()) {
                            Text(
                                text = step.detail,
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.textSecondary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun AgentSummaryCard(agentTask: FfiAgentTaskReport?, recentTasks: List<FfiAgentTaskReport>) {
    val tokens = TelekinTheme.tokens
    DrawerSectionLabel(icon = LucideIcons.ScrollText, text = "操控总结")
    val latestFinished = recentTasks.firstOrNull()
    val report = agentTask ?: latestFinished
    val summaryReport = if (report != null && (report.status == "running" || report.status == "idle")) {
        latestFinished
    } else {
        report
    }
    if (summaryReport == null) {
        InkHintCard(
            icon = LucideIcons.Info,
            text = "任务结束后将在此显示总结。",
        )
        return
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .inkSurface(
                fill = tokens.elevated,
                borderColor = tokens.textPrimary,
                borderWidth = 1.9.dp,
                radius = 16.dp,
                seed = 41,
                wobble = 0.8.dp,
            )
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        AgentBadges(summaryReport)
        Text(
            text = summaryReport.summary?.takeIf { it.isNotBlank() }
                ?: summaryReport.lastError?.takeIf { it.isNotBlank() }
                ?: "任务结束后将在此显示总结。",
            style = MaterialTheme.typography.bodySmall,
            color = tokens.textPrimary,
        )
    }
    if (recentTasks.isNotEmpty()) {
        Text(
            text = "近期任务",
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.Bold,
            color = tokens.textPrimary,
        )
        recentTasks.take(5).forEach { task ->
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .inkSurface(
                        fill = tokens.surface,
                        borderColor = tokens.textPrimary.copy(alpha = 0.8f),
                        borderWidth = 1.7.dp,
                        radius = 14.dp,
                        seed = task.taskId.hashCode(),
                        wobble = 0.7.dp,
                    )
                    .padding(10.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                AgentBadges(task)
                Text(
                    text = task.summary?.takeIf { it.isNotBlank() }
                        ?: task.lastError?.takeIf { it.isNotBlank() }
                        ?: task.goal,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textSecondary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun AgentBadges(report: FfiAgentTaskReport) {
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        InkBadge(
            text = agentSourceLabel(report.source),
            icon = if (report.source == "builtin_agent") LucideIcons.Bot else LucideIcons.Plug,
        )
        InkBadge(
            text = agentStatusLabel(report.status),
            icon = when (report.status) {
                "completed" -> LucideIcons.CircleCheck
                "failed" -> LucideIcons.CircleX
                "interrupted_by_human" -> LucideIcons.Hand
                "running" -> LucideIcons.LoaderCircle
                else -> LucideIcons.CircleDot
            },
            accent = report.status == "running",
        )
    }
}

private fun agentOwnershipLabel(mode: String): String = when (mode) {
    "builtin_agent" -> "内置 Agent 操控中"
    "external_agent" -> "外部 MCP Agent 操控中"
    "human" -> "人工控制中"
    else -> "未分配"
}

private fun agentSourceLabel(source: String): String = when (source) {
    "builtin_agent" -> "内置 Agent"
    "external_agent" -> "外部 MCP Agent"
    "human" -> "人工"
    else -> "未分配"
}

private fun agentStatusLabel(status: String): String = when (status) {
    "idle" -> "待执行"
    "running" -> "执行中"
    "completed" -> "已完成"
    "interrupted_by_human" -> "已被人工接管"
    "failed" -> "执行失败"
    "cancelled" -> "已取消"
    else -> status
}

private fun agentChannelLabel(channel: String): String = when (channel) {
    "ui_tree" -> "控件树"
    "hybrid" -> "混合"
    "vision" -> "视觉"
    else -> channel
}

private fun agentStepStatusLabel(status: String): String = when (status) {
    "observed" -> "已观测"
    "injected" -> "已注入"
    "dry_run" -> "试运行"
    "rejected" -> "被拒绝"
    "interrupted" -> "被中断"
    "partially_injected" -> "部分注入"
    else -> status
}

@Composable
private fun DrawerSwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    enabled: Boolean = true,
    onCheckedChange: (Boolean) -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.SemiBold,
                color = if (enabled) tokens.textPrimary else tokens.textSecondary,
            )
            Text(text = subtitle, style = MaterialTheme.typography.labelSmall, color = tokens.textSecondary)
        }
        Box(
            modifier = Modifier.width(58.dp),
            contentAlignment = Alignment.CenterEnd,
        ) {
            InkSwitch(checked = checked, enabled = enabled, onCheckedChange = onCheckedChange)
        }
    }
}

@Composable
private fun SliderRow(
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
                fontWeight = FontWeight.Bold,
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
private fun DrawerChoiceChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) 0.95f else 1f,
        animationSpec = tween(durationMillis = 110, easing = FastOutSlowInEasing),
        label = "drawer-chip-press",
    )
    val fill by animateColorAsState(
        targetValue = if (selected) tokens.accentPrimary else tokens.surface,
        animationSpec = tween(durationMillis = 150, easing = FastOutSlowInEasing),
        label = "drawer-chip-fill",
    )
    val contentColor by animateColorAsState(
        targetValue = if (selected) tokens.accentForeground else tokens.textPrimary,
        animationSpec = tween(durationMillis = 150, easing = FastOutSlowInEasing),
        label = "drawer-chip-content",
    )
    Box(
        modifier = modifier
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .inkSurface(
                fill = fill,
                borderColor = tokens.textPrimary,
                borderWidth = if (selected) 2.2.dp else 1.8.dp,
                radius = 12.dp,
                seed = label.hashCode(),
                wobble = 0.65.dp,
            )
            .clickable(
                interactionSource = interaction,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(horizontal = 11.dp, vertical = 7.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
            color = contentColor,
            maxLines = 1,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
private fun InkOutlinedField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    placeholder: String? = null,
    singleLine: Boolean = false,
    minLines: Int = 1,
    maxLines: Int = 4,
    visualTransformation: VisualTransformation = VisualTransformation.None,
) {
    val tokens = TelekinTheme.tokens
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label) },
        placeholder = placeholder?.let { hint ->
            { Text(hint, color = tokens.textSecondary) }
        },
        singleLine = singleLine,
        minLines = if (singleLine) 1 else minLines,
        maxLines = if (singleLine) 1 else maxLines,
        visualTransformation = visualTransformation,
        shape = MaterialTheme.shapes.small,
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = tokens.accentPrimary,
            unfocusedBorderColor = tokens.textPrimary.copy(alpha = 0.45f),
            disabledBorderColor = tokens.textPrimary.copy(alpha = 0.18f),
            focusedLabelColor = tokens.accentPrimary,
            unfocusedLabelColor = tokens.textSecondary,
            focusedContainerColor = tokens.surface,
            unfocusedContainerColor = tokens.surface,
            disabledContainerColor = tokens.surface,
            cursorColor = tokens.accentPrimary,
            focusedTextColor = tokens.textPrimary,
            unfocusedTextColor = tokens.textPrimary,
            focusedPlaceholderColor = tokens.textSecondary,
            unfocusedPlaceholderColor = tokens.textSecondary,
        ),
        modifier = modifier,
    )
}

@Composable
private fun InkProgressBar(
    progress: Float,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    Canvas(modifier = modifier.fillMaxWidth().height(8.dp)) {
        val clamped = progress.coerceIn(0f, 1f)
        val cy = size.height * 0.5f
        val amp = 1.1.dp.toPx()
        val base = Path().apply {
            moveTo(0f, cy)
            var x = 0f
            var i = 0
            while (x <= size.width) {
                lineTo(x, cy + sin(i * 1.8f) * amp)
                x += 10.dp.toPx().coerceAtLeast(2f)
                i++
            }
        }
        drawPath(
            path = base,
            color = tokens.textPrimary.copy(alpha = 0.22f),
            style = Stroke(width = 2.2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
        if (clamped > 0f) {
            val w = size.width * clamped
            val filled = Path().apply {
                moveTo(0f, cy)
                var x = 0f
                var i = 0
                while (x <= w) {
                    lineTo(x.coerceAtMost(w), cy + sin(i * 1.8f) * amp)
                    x += 10.dp.toPx().coerceAtLeast(2f)
                    i++
                }
            }
            drawPath(
                path = filled,
                color = tokens.accentPrimary,
                style = Stroke(width = 2.8.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round),
            )
        }
    }
}

private fun formatBytes(bytes: ULong): String {
    val v = bytes.toDouble()
    return when {
        v >= 1024 * 1024 * 1024 -> String.format(Locale.US, "%.2f GB", v / (1024.0 * 1024.0 * 1024.0))
        v >= 1024 * 1024 -> String.format(Locale.US, "%.1f MB", v / (1024.0 * 1024.0))
        v >= 1024 -> String.format(Locale.US, "%.1f KB", v / 1024.0)
        else -> "${bytes.toInt()} B"
    }
}
