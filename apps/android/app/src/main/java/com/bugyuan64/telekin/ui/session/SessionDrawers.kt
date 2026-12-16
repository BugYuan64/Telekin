package com.bugyuan64.telekin.ui.session

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.AutoFixHigh
import androidx.compose.material.icons.rounded.Bolt
import androidx.compose.material.icons.rounded.Cancel
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Keyboard
import androidx.compose.material.icons.rounded.Monitor
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.RestartAlt
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.UploadFile
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.core.toFfi
import com.bugyuan64.telekin.core.toPref
import com.bugyuan64.telekin.data.MobileTouchMode
import com.bugyuan64.telekin.input.MacroEngine
import com.bugyuan64.telekin.input.NamedRemoteShortcut
import com.bugyuan64.telekin.input.NamedShortcutKind
import com.bugyuan64.telekin.media.MIME_VIDEO_AV1
import com.bugyuan64.telekin.media.MIME_VIDEO_AVC
import com.bugyuan64.telekin.media.MIME_VIDEO_HEVC
import com.bugyuan64.telekin.media.QualityIssueSeverity
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.media.QualityProfileInput
import com.bugyuan64.telekin.media.QualitySemantics
import com.bugyuan64.telekin.media.QualityTier
import com.bugyuan64.telekin.media.StreamChromaPreference
import com.bugyuan64.telekin.media.StreamCodecPreference
import com.bugyuan64.telekin.media.StreamColorDepthPreference
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import uniffi.telekin_core.FfiFileTransferSnapshot
import uniffi.telekin_core.FfiFileTransferStatus
import java.util.Locale
import kotlin.math.roundToInt

private enum class DrawerTab(val label: String) {
    OPS("操作"),
    DISPLAY("画质/屏幕"),
    CLIPBOARD_FILES("剪贴板/文件"),
    SHORTCUTS("快捷指令"),
}

@Composable
fun SessionDrawers(
    coreBridge: CoreBridge,
    hostName: String,
    floatingMouseVisible: Boolean,
    keymapVisible: Boolean,
    onToggleFloatingMouse: (Boolean) -> Unit,
    onToggleKeymap: (Boolean) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    var activeTab by rememberSaveable { mutableStateOf(DrawerTab.OPS) }

    Box(modifier = modifier.fillMaxSize()) {
        // Scrim backdrop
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

        // Right-aligned modal side drawer sheet (landscape optimized)
        Surface(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .fillMaxHeight()
                .fillMaxWidth(0.72f)
                .widthIn(min = 320.dp, max = 460.dp)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = {},
                ),
            shape = RoundedCornerShape(topStart = 20.dp, bottomStart = 20.dp),
            color = tokens.surface,
            border = BorderStroke(1.dp, tokens.borderSubtle),
            shadowElevation = 10.dp,
        ) {
            Column(modifier = Modifier.fillMaxSize()) {
                // Header
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "控制中心",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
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
                    IconButton(onClick = onDismiss) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "关闭控制中心",
                            tint = tokens.textSecondary,
                        )
                    }
                }

                // 4-tab bar
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 12.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(tokens.elevated)
                        .padding(3.dp),
                    horizontalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    DrawerTab.entries.forEach { tab ->
                        val selected = activeTab == tab
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .clip(RoundedCornerShape(8.dp))
                                .background(if (selected) tokens.surface else tokens.elevated)
                                .clickable { activeTab = tab }
                                .padding(vertical = 8.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = tab.label,
                                style = MaterialTheme.typography.labelSmall,
                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                color = if (selected) tokens.accentPrimary else tokens.textSecondary,
                                maxLines = 1,
                            )
                        }
                    }
                }

                Spacer(modifier = Modifier.height(8.dp))
                HorizontalDivider(color = tokens.borderSubtle)

                // Tab Content
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    when (activeTab) {
                        DrawerTab.OPS -> OpsTabContent(
                            coreBridge = coreBridge,
                            floatingMouseVisible = floatingMouseVisible,
                            keymapVisible = keymapVisible,
                            onToggleFloatingMouse = onToggleFloatingMouse,
                            onToggleKeymap = onToggleKeymap,
                        )

                        DrawerTab.DISPLAY -> DisplayQualityTabContent(coreBridge = coreBridge)

                        DrawerTab.CLIPBOARD_FILES -> ClipboardFilesTabContent(coreBridge = coreBridge)

                        DrawerTab.SHORTCUTS -> ShortcutsTabContent(coreBridge = coreBridge)
                    }
                }
            }
        }
    }
}

@Composable
private fun OpsTabContent(
    coreBridge: CoreBridge,
    floatingMouseVisible: Boolean,
    keymapVisible: Boolean,
    onToggleFloatingMouse: (Boolean) -> Unit,
    onToggleKeymap: (Boolean) -> Unit,
) {
    val tokens = TelekinTheme.tokens
    val prefs by coreBridge.prefsStore.state.collectAsState()

    Text(
        text = "触控交互模式",
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
        color = tokens.textPrimary,
    )

    // Strictly ONLY 2 touch mode chips: Immersive & Trackpad
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        TouchModeCard(
            title = "沉浸鼠标",
            subtitle = "380ms 长按右键",
            selected = prefs.touchMode == MobileTouchMode.IMMERSIVE,
            onClick = { coreBridge.prefsStore.touchMode = MobileTouchMode.IMMERSIVE },
            modifier = Modifier.weight(1f),
        )
        TouchModeCard(
            title = "相对触控",
            subtitle = "450ms 长按右键",
            selected = prefs.touchMode == MobileTouchMode.TRACKPAD,
            onClick = { coreBridge.prefsStore.touchMode = MobileTouchMode.TRACKPAD },
            modifier = Modifier.weight(1f),
        )
    }

    HorizontalDivider(color = tokens.borderSubtle)

    // Pointer sensitivity slider
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(
            text = "光标灵敏度",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.textPrimary,
        )
        Text(
            text = String.format(Locale.US, "%.2fx", prefs.pointerSensitivity),
            style = MaterialTheme.typography.labelLarge,
            color = tokens.accentPrimary,
        )
    }
    Slider(
        value = prefs.pointerSensitivity,
        onValueChange = { coreBridge.prefsStore.pointerSensitivity = it },
        valueRange = 0.25f..3.0f,
    )

    // Wheel speed slider
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(
            text = "滚轮速度",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.textPrimary,
        )
        Text(
            text = String.format(Locale.US, "%.2fx", prefs.wheelSpeed),
            style = MaterialTheme.typography.labelLarge,
            color = tokens.accentPrimary,
        )
    }
    Slider(
        value = prefs.wheelSpeed,
        onValueChange = { coreBridge.prefsStore.wheelSpeed = it },
        valueRange = 0.25f..3.0f,
    )

    DrawerSwitchRow(
        title = "自然滚动方向",
        subtitle = "双指滑动方向与内容移动一致",
        checked = prefs.naturalScroll,
        onCheckedChange = { coreBridge.prefsStore.naturalScroll = it },
    )
    DrawerSwitchRow(
        title = "自适应指针曲线",
        subtitle = "微移精准定位，快速滑动加速跨屏",
        checked = prefs.adaptivePointerCurve,
        onCheckedChange = { coreBridge.prefsStore.adaptivePointerCurve = it },
    )
    DrawerSwitchRow(
        title = "惯性双指滚动",
        subtitle = "抬手后平滑减速滑行",
        checked = prefs.inertialScroll,
        onCheckedChange = { coreBridge.prefsStore.inertialScroll = it },
    )
    DrawerSwitchRow(
        title = "触觉振动反馈",
        subtitle = "点击、右键长按与拖拽启动轻震反馈",
        checked = prefs.hapticFeedback,
        onCheckedChange = { coreBridge.prefsStore.hapticFeedback = it },
    )

    HorizontalDivider(color = tokens.borderSubtle)

    DrawerSwitchRow(
        title = "悬浮鼠标按键",
        subtitle = "底部 L / M / R 按键与右侧滚轮滑条",
        checked = floatingMouseVisible,
        onCheckedChange = onToggleFloatingMouse,
    )
    DrawerSwitchRow(
        title = "虚拟按键映射",
        subtitle = "虚拟摇杆、技能轮盘与自定义按键方案",
        checked = keymapVisible,
        onCheckedChange = onToggleKeymap,
    )

    Surface(
        shape = RoundedCornerShape(10.dp),
        color = tokens.elevated,
    ) {
        Text(
            text = "手势提示：单指轻点左键 · 双击按住拖拽 · 长按右键 · 双指捏合缩放 · 双指滚动 · 三指轻点中键",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.textSecondary,
            modifier = Modifier.padding(10.dp),
        )
    }
}

@Composable
private fun TouchModeCard(
    title: String,
    subtitle: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    Surface(
        modifier = modifier.clickable(onClick = onClick),
        shape = RoundedCornerShape(12.dp),
        color = if (selected) tokens.accentPrimary.copy(alpha = 0.14f) else tokens.elevated,
        border = BorderStroke(
            width = if (selected) 1.5.dp else 1.dp,
            color = if (selected) tokens.accentPrimary else tokens.borderSubtle,
        ),
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.SemiBold,
                color = if (selected) tokens.accentPrimary else tokens.textPrimary,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DisplayQualityTabContent(coreBridge: CoreBridge) {
    val tokens = TelekinTheme.tokens
    val streamOpts by coreBridge.currentStreamOptions.collectAsState()
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val deviceCodecSummary by coreBridge.deviceCodecSummary.collectAsState()
    val clampNotice by coreBridge.streamClampNotice.collectAsState()
    val featureState by coreBridge.featureState.collectAsState()
    val hosts by coreBridge.hosts.collectAsState()
    val sessionHostId by coreBridge.sessionHostId.collectAsState()
    val currentHost = remember(hosts, sessionHostId) {
        hosts.firstOrNull { it.hostId == sessionHostId }
    }

    StreamQualityControls(
        coreBridge = coreBridge,
        prefs = prefs,
        summary = deviceCodecSummary,
        clampNotice = clampNotice,
    )

    // Multi-monitor picker
    val monitors = currentHost?.monitors.orEmpty()
    if (monitors.isNotEmpty()) {
        HorizontalDivider(color = tokens.borderSubtle)
        Text(
            text = "显示器切换 (${monitors.size})",
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = tokens.textPrimary,
        )
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            monitors.forEach { mon ->
                val isSelected = streamOpts.monitorIndex == mon.index ||
                    (streamOpts.monitorIndex == null && mon.primary)
                Surface(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { coreBridge.selectMonitor(mon.index) },
                    shape = RoundedCornerShape(10.dp),
                    color = if (isSelected) tokens.accentPrimary.copy(alpha = 0.14f) else tokens.elevated,
                    border = BorderStroke(
                        1.dp,
                        if (isSelected) tokens.accentPrimary else tokens.borderSubtle,
                    ),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Monitor,
                            contentDescription = null,
                            tint = if (isSelected) tokens.accentPrimary else tokens.textSecondary,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = "#${mon.index + 1u} ${mon.name.ifBlank { "显示器" }}${if (mon.primary) " (主屏)" else ""}",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.textPrimary,
                            modifier = Modifier.weight(1f),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = "${mon.width}×${mon.height}",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.textSecondary,
                        )
                    }
                }
            }
        }
    }

    HorizontalDivider(color = tokens.borderSubtle)

    // Audio & Host controls
    DrawerSwitchRow(
        title = "接收远端声音",
        subtitle = "48kHz Stereo Opus 低延迟音频",
        checked = prefs.audioEnabled,
        onCheckedChange = { coreBridge.setSessionAudioEnabled(it) },
    )
    DrawerSwitchRow(
        title = "语音降噪 / AEC",
        subtitle = "开启通信模式回声消除",
        checked = prefs.voiceAec,
        onCheckedChange = { coreBridge.setSessionVoiceAec(it) },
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
    val privacySupported = featureState?.privacySupported ?: false
    DrawerSwitchRow(
        title = "隐私黑屏",
        subtitle = if (privacySupported) {
            "关闭被控端物理显示器画面"
        } else {
            "当前主机未启用或不支持隐私黑屏"
        },
        checked = privacyActive,
        enabled = privacySupported,
        onCheckedChange = { coreBridge.setPrivacyScreen(it) },
    )

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        OutlinedButton(
            onClick = { coreBridge.sendSas() },
            enabled = featureState?.sasSupported != false,
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.weight(1f),
        ) {
            Icon(
                imageVector = Icons.Rounded.Security,
                contentDescription = null,
                modifier = Modifier.size(16.dp),
            )
            Spacer(modifier = Modifier.width(5.dp))
            Text("Ctrl+Alt+Del", maxLines = 1)
        }
        OutlinedButton(
            onClick = { coreBridge.requestKeyframe() },
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.weight(1f),
        ) {
            Icon(
                imageVector = Icons.Rounded.Refresh,
                contentDescription = null,
                modifier = Modifier.size(16.dp),
            )
            Spacer(modifier = Modifier.width(5.dp))
            Text("请求关键帧", maxLines = 1)
        }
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

    // Remote Clipboard Viewer
    Text(
        text = "远端剪贴板内容",
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
        color = tokens.textPrimary,
    )
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = tokens.elevated,
        border = BorderStroke(1.dp, tokens.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = remoteClipboard.ifBlank { "尚未收到 Windows 剪贴板文本" },
                style = MaterialTheme.typography.bodyMedium,
                color = if (remoteClipboard.isBlank()) tokens.textSecondary else tokens.textPrimary,
                maxLines = 4,
                overflow = TextOverflow.Ellipsis,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                OutlinedButton(
                    onClick = {
                        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                        cm?.setPrimaryClip(ClipData.newPlainText("Telekin", remoteClipboard))
                        feedbackHint = "已复制到手机剪贴板"
                    },
                    enabled = remoteClipboard.isNotEmpty(),
                    shape = RoundedCornerShape(8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ContentCopy,
                        contentDescription = null,
                        modifier = Modifier.size(15.dp),
                    )
                    Spacer(modifier = Modifier.width(5.dp))
                    Text("复制到本机")
                }
            }
        }
    }

    // Push clipboard text to Windows
    OutlinedTextField(
        value = outboundText,
        onValueChange = { outboundText = it },
        label = { Text("发送文本到 Windows 剪贴板") },
        minLines = 2,
        maxLines = 4,
        modifier = Modifier.fillMaxWidth(),
    )
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        OutlinedButton(
            onClick = {
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                val clipText = cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString()
                if (!clipText.isNullOrEmpty()) {
                    outboundText = clipText
                }
            },
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.weight(1f),
        ) {
            Icon(
                imageVector = Icons.Rounded.ContentPaste,
                contentDescription = null,
                modifier = Modifier.size(16.dp),
            )
            Spacer(modifier = Modifier.width(5.dp))
            Text("读取本机")
        }
        Button(
            onClick = {
                if (outboundText.isNotEmpty()) {
                    coreBridge.sendClipboard(outboundText)
                    feedbackHint = "已同步到 Windows 剪贴板"
                }
            },
            enabled = outboundText.isNotEmpty(),
            shape = RoundedCornerShape(10.dp),
            colors = ButtonDefaults.buttonColors(
                containerColor = tokens.accentPrimary,
                contentColor = tokens.accentForeground,
            ),
            modifier = Modifier.weight(1f),
        ) {
            Icon(
                imageVector = Icons.AutoMirrored.Rounded.Send,
                contentDescription = null,
                modifier = Modifier.size(16.dp),
            )
            Spacer(modifier = Modifier.width(5.dp))
            Text("发送剪贴板")
        }
    }

    if (!feedbackHint.isNullOrBlank()) {
        Text(
            text = feedbackHint.orEmpty(),
            style = MaterialTheme.typography.labelSmall,
            color = tokens.statusOk,
        )
    }

    HorizontalDivider(color = tokens.borderSubtle)

    // File transfer section
    Text(
        text = "文件传输到 Windows",
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
        color = tokens.textPrimary,
    )
    Button(
        onClick = { filePickerLauncher.launch(arrayOf("*/*")) },
        shape = RoundedCornerShape(10.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = tokens.accentPrimary,
            contentColor = tokens.accentForeground,
        ),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Icon(
            imageVector = Icons.Rounded.UploadFile,
            contentDescription = null,
            modifier = Modifier.size(18.dp),
        )
        Spacer(modifier = Modifier.width(6.dp))
        Text("选择本机文件发送")
    }

    if (fileTransfers.isEmpty()) {
        Text(
            text = "暂无传输任务，发送后的文件将自动保存到 Windows 下载目录。",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.textSecondary,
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

    val (statusLabel, statusColor) = when (transfer.status) {
        FfiFileTransferStatus.OFFERING -> "准备发送" to tokens.accentPrimary
        FfiFileTransferStatus.TRANSFERRING -> "${(progress * 100).roundToInt()}%" to tokens.accentPrimary
        FfiFileTransferStatus.PAUSED -> "已暂停" to tokens.statusWarn
        FfiFileTransferStatus.COMPLETED -> "已完成" to tokens.statusOk
        FfiFileTransferStatus.SKIPPED -> "已跳过" to tokens.textSecondary
        FfiFileTransferStatus.CANCELLED -> "已取消" to tokens.textSecondary
        FfiFileTransferStatus.ERROR -> "失败" to tokens.statusDanger
    }

    Surface(
        shape = RoundedCornerShape(10.dp),
        color = tokens.elevated,
        border = BorderStroke(1.dp, tokens.borderSubtle),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = transfer.fileName,
                        style = MaterialTheme.typography.bodyMedium,
                        fontWeight = FontWeight.Medium,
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
                    IconButton(
                        onClick = onCancel,
                        modifier = Modifier.size(28.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Cancel,
                            contentDescription = "取消传输",
                            tint = tokens.statusDanger,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
            if (canCancel) {
                LinearProgressIndicator(
                    progress = { progress },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(4.dp)
                        .clip(RoundedCornerShape(2.dp)),
                    color = tokens.accentPrimary,
                )
            }
            if (!transfer.error.isNullOrBlank()) {
                Text(
                    text = transfer.error.orEmpty(),
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.statusDanger,
                )
            }
        }
    }
}

@Composable
private fun ShortcutsTabContent(coreBridge: CoreBridge) {
    val tokens = TelekinTheme.tokens
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val runningMacroName by coreBridge.runningMacroName.collectAsState()
    val items = prefs.namedShortcuts

    var showEditorDialog by remember { mutableStateOf(false) }
    var editingTarget by remember { mutableStateOf<NamedRemoteShortcut?>(null) }
    var deletingTarget by remember { mutableStateOf<NamedRemoteShortcut?>(null) }
    var showRestoreDialog by remember { mutableStateOf(false) }

    // Header with Create & Restore Defaults
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(
            text = "快捷指令与宏 (${items.size})",
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = tokens.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Row(
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(
                onClick = {
                    editingTarget = null
                    showEditorDialog = true
                },
            ) {
                Icon(
                    imageVector = Icons.Rounded.Add,
                    contentDescription = null,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(2.dp))
                Text("新建")
            }
            TextButton(onClick = { showRestoreDialog = true }) {
                Icon(
                    imageVector = Icons.Rounded.RestartAlt,
                    contentDescription = null,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(2.dp))
                Text("还原默认")
            }
        }
    }

    // Active running macro banner
    val activeMacro = runningMacroName?.takeIf { it.isNotBlank() }
    if (activeMacro != null) {
        Surface(
            shape = RoundedCornerShape(12.dp),
            color = tokens.statusWarn.copy(alpha = 0.14f),
            border = BorderStroke(1.dp, tokens.statusWarn.copy(alpha = 0.65f)),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Bolt,
                    contentDescription = null,
                    tint = tokens.statusWarn,
                    modifier = Modifier.size(18.dp),
                )
                Text(
                    text = "正在执行宏：$activeMacro",
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.Medium,
                    color = tokens.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Button(
                    onClick = { coreBridge.stopRunningMacro() },
                    colors = ButtonDefaults.buttonColors(containerColor = tokens.statusDanger),
                    shape = RoundedCornerShape(8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Stop,
                        contentDescription = null,
                        modifier = Modifier.size(15.dp),
                    )
                    Spacer(modifier = Modifier.width(3.dp))
                    Text("停止宏")
                }
            }
        }
    }

    if (items.isEmpty()) {
        Surface(
            shape = RoundedCornerShape(12.dp),
            color = tokens.elevated,
            border = BorderStroke(1.dp, tokens.borderSubtle),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(
                text = "暂无快捷指令或宏，点击右上角「+ 新建」添加自定义快捷键或多步宏。",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.textSecondary,
                modifier = Modifier.padding(14.dp),
            )
        }
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items.forEach { item ->
                val isMacro = item.kind == NamedShortcutKind.MACRO
                val summary = if (isMacro) {
                    "${item.steps.size} 步宏"
                } else {
                    MacroEngine.formatKeyCodesSummary(item.codes)
                }
                Surface(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { coreBridge.triggerNamedShortcut(item) },
                    shape = RoundedCornerShape(12.dp),
                    color = tokens.elevated,
                    border = BorderStroke(
                        1.dp,
                        if (isMacro) tokens.statusWarn.copy(alpha = 0.45f) else tokens.borderSubtle,
                    ),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(start = 12.dp, end = 6.dp, top = 8.dp, bottom = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = if (isMacro) Icons.Rounded.Bolt else Icons.Rounded.Keyboard,
                            contentDescription = null,
                            tint = if (isMacro) tokens.statusWarn else tokens.accentPrimary,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(10.dp))
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                text = item.name,
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.SemiBold,
                                color = tokens.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = summary,
                                style = MaterialTheme.typography.labelSmall,
                                color = if (isMacro) tokens.statusWarn else tokens.accentPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        IconButton(
                            onClick = {
                                editingTarget = item
                                showEditorDialog = true
                            },
                            modifier = Modifier.size(32.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Edit,
                                contentDescription = "编辑",
                                tint = tokens.textSecondary,
                                modifier = Modifier.size(17.dp),
                            )
                        }
                        IconButton(
                            onClick = { deletingTarget = item },
                            modifier = Modifier.size(32.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.DeleteOutline,
                                contentDescription = "删除",
                                tint = tokens.statusDanger,
                                modifier = Modifier.size(17.dp),
                            )
                        }
                    }
                }
            }
        }
    }

    HorizontalDivider(color = tokens.borderSubtle)

    OutlinedButton(
        onClick = { coreBridge.releaseAllKeys() },
        shape = RoundedCornerShape(10.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text("释放全部按住按键（防卡键）")
    }

    // Create / Edit Shortcut or Macro Dialog
    if (showEditorDialog) {
        NamedShortcutEditorDialog(
            existing = editingTarget,
            onSave = { draft ->
                coreBridge.prefsStore.upsertNamedShortcut(draft)
            },
            onSaved = {
                showEditorDialog = false
                editingTarget = null
            },
            onDismiss = {
                showEditorDialog = false
                editingTarget = null
            },
        )
    }

    // Delete Confirmation Dialog
    deletingTarget?.let { target ->
        AlertDialog(
            onDismissRequest = { deletingTarget = null },
            title = { Text("删除快捷指令") },
            text = { Text("确定要删除快捷键「${target.name}」？") },
            confirmButton = {
                Button(
                    onClick = {
                        coreBridge.prefsStore.deleteNamedShortcut(target.id)
                        deletingTarget = null
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = tokens.statusDanger),
                ) {
                    Text("删除")
                }
            },
            dismissButton = {
                TextButton(onClick = { deletingTarget = null }) {
                    Text("取消")
                }
            },
        )
    }

    // Restore Defaults Confirmation Dialog
    if (showRestoreDialog) {
        AlertDialog(
            onDismissRequest = { showRestoreDialog = false },
            title = { Text("还原默认快捷键与宏") },
            text = { Text("确定要还原默认快捷键与宏？自定义条目将被重置。") },
            confirmButton = {
                Button(
                    onClick = {
                        coreBridge.prefsStore.restoreDefaultNamedShortcuts()
                        showRestoreDialog = false
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = tokens.statusWarn),
                ) {
                    Text("还原默认")
                }
            },
            dismissButton = {
                TextButton(onClick = { showRestoreDialog = false }) {
                    Text("取消")
                }
            },
        )
    }
}

@Composable
private fun NamedShortcutEditorDialog(
    existing: NamedRemoteShortcut?,
    onSave: (NamedRemoteShortcut) -> Result<List<NamedRemoteShortcut>>,
    onSaved: () -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    var kind by remember(existing?.id) {
        mutableStateOf(existing?.kind ?: NamedShortcutKind.SHORTCUT)
    }
    var nameDraft by remember(existing?.id) {
        mutableStateOf(existing?.name ?: "")
    }
    var comboExprDraft by remember(existing?.id) {
        mutableStateOf(
            if (existing?.kind == NamedShortcutKind.SHORTCUT) {
                MacroEngine.formatKeyCodesSummary(existing.codes)
            } else {
                ""
            },
        )
    }
    var macroLinesDraft by remember(existing?.id) {
        mutableStateOf(
            if (existing?.kind == NamedShortcutKind.MACRO) {
                MacroEngine.serializeMacroStepsToLines(existing.steps)
            } else {
                "Ctrl+A | 80\nCtrl+C | 0"
            },
        )
    }
    var errorText by remember(existing?.id) { mutableStateOf<String?>(null) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(
                text = if (existing == null) "新建快捷指令 / 宏" else "编辑快捷指令 / 宏",
                style = MaterialTheme.typography.titleMedium,
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                // Segmented kind toggle
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(tokens.elevated)
                        .padding(3.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    listOf(
                        NamedShortcutKind.SHORTCUT to "组合快捷键",
                        NamedShortcutKind.MACRO to "多步宏",
                    ).forEach { (itemKind, label) ->
                        val selected = kind == itemKind
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .clip(RoundedCornerShape(8.dp))
                                .background(if (selected) tokens.surface else tokens.elevated)
                                .clickable {
                                    kind = itemKind
                                    errorText = null
                                }
                                .padding(vertical = 8.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = label,
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                color = if (selected) tokens.accentPrimary else tokens.textSecondary,
                            )
                        }
                    }
                }

                OutlinedTextField(
                    value = nameDraft,
                    onValueChange = {
                        nameDraft = it.take(MacroEngine.MAX_SHORTCUT_NAME_LENGTH)
                        errorText = null
                    },
                    label = { Text("名称") },
                    placeholder = { Text(if (kind == NamedShortcutKind.MACRO) "例如：全选并复制" else "例如：系统截图") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )

                if (kind == NamedShortcutKind.SHORTCUT) {
                    OutlinedTextField(
                        value = comboExprDraft,
                        onValueChange = {
                            comboExprDraft = it
                            errorText = null
                        },
                        label = { Text("组合快捷键表达式") },
                        placeholder = { Text("如 Ctrl+Shift+S、Alt+F4、Win+D") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    val parsedCodes = remember(comboExprDraft) {
                        MacroEngine.parseKeyCodesExpression(comboExprDraft)
                    }
                    if (parsedCodes.isNotEmpty()) {
                        Text(
                            text = "解析预览：${MacroEngine.formatKeyCodesSummary(parsedCodes)}",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.accentPrimary,
                        )
                    }
                } else {
                    OutlinedTextField(
                        value = macroLinesDraft,
                        onValueChange = {
                            macroLinesDraft = it
                            errorText = null
                        },
                        label = { Text("多步宏动作（每行一步）") },
                        placeholder = { Text("Ctrl+A | 80\ntext:hello | 50\nEnter | 0") },
                        minLines = 4,
                        maxLines = 8,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Text(
                        text = "格式：按键组合 | 延迟毫秒 或 text:文本内容 | 延迟毫秒（最多 ${MacroEngine.MAX_MACRO_STEPS} 步，延迟 0~${MacroEngine.MAX_MACRO_STEP_DELAY_MS}ms）",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.textSecondary,
                    )
                }

                if (!errorText.isNullOrBlank()) {
                    Text(
                        text = errorText.orEmpty(),
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.statusDanger,
                    )
                }
            }
        },
        confirmButton = {
            Button(
                onClick = {
                    val trimmedName = nameDraft.trim()
                    if (trimmedName.isEmpty()) {
                        errorText = "请填写名称"
                        return@Button
                    }
                    val draft: NamedRemoteShortcut = when (kind) {
                        NamedShortcutKind.SHORTCUT -> {
                            val codes = MacroEngine.parseKeyCodesExpression(comboExprDraft)
                            if (codes.isEmpty()) {
                                errorText = "无法识别快捷键表达式，请使用如 Ctrl+Shift+S 或 Alt+F4"
                                return@Button
                            }
                            NamedRemoteShortcut(
                                id = existing?.id ?: "custom-sc-${System.currentTimeMillis()}",
                                name = trimmedName,
                                kind = NamedShortcutKind.SHORTCUT,
                                codes = codes,
                                steps = emptyList(),
                                builtin = existing?.builtin ?: false,
                            )
                        }

                        NamedShortcutKind.MACRO -> {
                            val parsed = MacroEngine.parseMacroLines(macroLinesDraft)
                            val steps = parsed.getOrElse { err ->
                                errorText = err.message ?: "宏步骤格式有误"
                                return@Button
                            }
                            NamedRemoteShortcut(
                                id = existing?.id ?: "custom-macro-${System.currentTimeMillis()}",
                                name = trimmedName,
                                kind = NamedShortcutKind.MACRO,
                                codes = emptyList(),
                                steps = steps,
                                builtin = existing?.builtin ?: false,
                            )
                        }
                    }

                    onSave(draft)
                        .onSuccess { onSaved() }
                        .onFailure { err ->
                            errorText = err.message ?: "保存失败"
                        }
                },
                colors = ButtonDefaults.buttonColors(
                    containerColor = tokens.accentPrimary,
                    contentColor = tokens.accentForeground,
                ),
            ) {
                Text("保存")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        },
    )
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
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.Medium,
                color = if (enabled) tokens.textPrimary else tokens.textSecondary,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }
        Spacer(modifier = Modifier.width(8.dp))
        Switch(
            checked = checked,
            enabled = enabled,
            onCheckedChange = onCheckedChange,
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun StreamQualityControls(
    coreBridge: CoreBridge,
    prefs: com.bugyuan64.telekin.data.PrefsSnapshot,
    summary: com.bugyuan64.telekin.media.SupportedCodecsSummary,
    clampNotice: String?,
) {
    val tokens = TelekinTheme.tokens
    var advancedOpen by rememberSaveable { mutableStateOf(false) }
    var codecOpen by rememberSaveable { mutableStateOf(false) }
    val maxFps = if (prefs.allowHighFps) QualityMath.HIGH_FPS_MAX else QualityMath.FPS_MAX
    val activeCodecMime = when (prefs.defaultCodec) {
        StreamCodecPreference.H264 -> MIME_VIDEO_AVC
        StreamCodecPreference.H265 -> MIME_VIDEO_HEVC
        StreamCodecPreference.AV1 -> MIME_VIDEO_AV1
    }
    val clamp = QualityMath.resolveEffectiveStreamClamp(
        tier = prefs.qualityTier,
        requestedFps = prefs.defaultFps,
        customMaxWidth = prefs.customMaxWidth,
        customBitrateKbps = prefs.customBitrateKbps,
        codecMime = activeCodecMime,
        summary = summary.takeIf { it.caps.isNotEmpty() },
    )
    val effectiveBitrate = clamp.effectiveBitrateKbps
    val displayClampNotice = clampNotice ?: clamp.clampNotice

    prefs.streamConfigMigrationNotice?.let { notice ->
        Surface(
            shape = RoundedCornerShape(10.dp),
            color = tokens.accentPrimary.copy(alpha = 0.12f),
            border = BorderStroke(1.dp, tokens.accentPrimary.copy(alpha = 0.4f)),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier.padding(10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = notice,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textPrimary,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = { coreBridge.dismissStreamMigrationNotice() }) {
                    Text("知道了")
                }
            }
        }
    }

    Text(
        text = "画质",
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
        color = tokens.textPrimary,
    )
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        QualityTier.entries.forEach { tier ->
            FilterChip(
                selected = prefs.qualityTier == tier,
                onClick = { coreBridge.setSessionQualityTier(tier) },
                label = {
                    Text(
                        text = tier.label,
                        maxLines = 1,
                        softWrap = false,
                    )
                },
                colors = FilterChipDefaults.filterChipColors(
                    selectedContainerColor = tokens.accentPrimary.copy(alpha = 0.16f),
                    selectedLabelColor = tokens.accentPrimary,
                ),
            )
        }
    }

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("帧率", style = MaterialTheme.typography.labelLarge, color = tokens.textPrimary)
        Text(
            text = if (clamp.fpsClamped) {
                "${prefs.defaultFps}fps → 实际 ${clamp.effectiveFps}fps"
            } else {
                "${prefs.defaultFps}fps"
            },
            style = MaterialTheme.typography.labelLarge,
            color = if (clamp.fpsClamped) tokens.statusWarn else tokens.accentPrimary,
        )
    }
    Slider(
        value = prefs.defaultFps.coerceIn(QualityMath.FPS_MIN, maxFps).toFloat(),
        onValueChange = { raw ->
            val stepped = ((raw / QualityMath.FPS_STEP).roundToInt() * QualityMath.FPS_STEP)
                .coerceIn(QualityMath.FPS_MIN, maxFps)
            coreBridge.setSessionFps(stepped)
        },
        valueRange = QualityMath.FPS_MIN.toFloat()..maxFps.toFloat(),
        steps = ((maxFps - QualityMath.FPS_MIN) / QualityMath.FPS_STEP) - 1,
    )
    displayClampNotice?.let { notice ->
        Surface(
            shape = RoundedCornerShape(8.dp),
            color = tokens.statusWarn.copy(alpha = 0.12f),
            border = BorderStroke(1.dp, tokens.statusWarn.copy(alpha = 0.45f)),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(
                text = notice,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.statusWarn,
                modifier = Modifier.padding(horizontal = 10.dp, vertical = 7.dp),
            )
        }
    }

    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(modifier = Modifier.weight(1f)) {
            Text("目标码率", style = MaterialTheme.typography.labelLarge, color = tokens.textPrimary)
            Text(
                text = if (prefs.customBitrateKbps != null) {
                    "手动覆盖 · ${QualityMath.formatBitrateMbps(effectiveBitrate)}"
                } else {
                    "自动 · ${QualityMath.formatBitrateMbps(effectiveBitrate)}（随画质与帧率缩放）"
                },
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }
        if (prefs.customBitrateKbps != null) {
            TextButton(onClick = { coreBridge.setSessionCustomBitrate(null) }) {
                Text("恢复自动")
            }
        }
    }

    TextButton(onClick = { advancedOpen = !advancedOpen }, modifier = Modifier.fillMaxWidth()) {
        Text(if (advancedOpen) "收起高级设置" else "高级设置")
    }
    if (advancedOpen) {
        val currentWidthCapFps = summary.maxFpsForWidth(activeCodecMime, prefs.defaultMaxWidth)
        DrawerSwitchRow(
            title = "解锁 120 fps",
            subtitle = if (currentWidthCapFps in 1..119) {
                "当前分辨率下本机解码上限为 ${currentWidthCapFps}fps，实际帧率将自动受限"
            } else {
                "将帧率滑块上限扩展至 120fps"
            },
            checked = prefs.allowHighFps,
            onCheckedChange = { coreBridge.setSessionAllowHighFps(it) },
        )

        val customBitrate = prefs.customBitrateKbps
        DrawerSwitchRow(
            title = "自定义码率覆盖",
            subtitle = if (customBitrate != null) {
                "当前 ${QualityMath.formatBitrateMbps(customBitrate)}"
            } else {
                "关闭时按画质与帧率自动计算"
            },
            checked = customBitrate != null,
            onCheckedChange = { enabled ->
                coreBridge.setSessionCustomBitrate(if (enabled) effectiveBitrate else null)
            },
        )
        if (customBitrate != null) {
            Slider(
                value = customBitrate.toFloat().coerceIn(300f, 50_000f),
                onValueChange = { raw ->
                    val stepped = ((raw / 100f).roundToInt() * 100).coerceIn(300, 50_000)
                    coreBridge.setSessionCustomBitrate(stepped)
                },
                valueRange = 300f..50_000f,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        Text("自定义最大宽度覆盖", style = MaterialTheme.typography.bodyMedium, color = tokens.textPrimary)
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            listOf<Pair<Int?, String>>(
                null to "跟随画质",
                1280 to "720p",
                1920 to "1080p",
                2560 to "2K",
                0 to "原画",
            ).forEach { (width, label) ->
                FilterChip(
                    selected = prefs.customMaxWidth == width,
                    onClick = { coreBridge.setSessionCustomMaxWidth(width) },
                    label = { Text(label) },
                )
            }
        }

        HorizontalDivider(color = tokens.borderSubtle)
        TextButton(onClick = { codecOpen = !codecOpen }, modifier = Modifier.fillMaxWidth()) {
            Text(if (codecOpen) "收起高级编码（实验）" else "高级编码（实验）")
        }
        if (codecOpen) {
            Text(
                text = "默认 H.264 硬解；以下选项为实验能力，仅在设备硬件支持时开放",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.statusWarn,
            )
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val codecs = buildList {
                    add(StreamCodecPreference.H264 to "H.264")
                    if (summary.hasHardwareHevc) add(StreamCodecPreference.H265 to "HEVC · 实验")
                    if (summary.hasHardwareAv1) add(StreamCodecPreference.AV1 to "AV1 · 实验")
                }
                codecs.forEach { (codec, label) ->
                    FilterChip(
                        selected = prefs.defaultCodec == codec,
                        onClick = { coreBridge.setSessionCodec(codec) },
                        label = { Text(label) },
                    )
                }
            }
            if (summary.supportsYuv444) {
                FilterChip(
                    selected = prefs.defaultChroma == StreamChromaPreference.YUV444,
                    onClick = {
                        val next = if (prefs.defaultChroma == StreamChromaPreference.YUV444) {
                            StreamChromaPreference.YUV420
                        } else {
                            StreamChromaPreference.YUV444
                        }
                        coreBridge.setSessionChroma(next)
                    },
                    label = { Text("4:4:4 · 实验") },
                )
            }
            if (summary.supports10Bit && summary.displaySupportsHdr10) {
                FilterChip(
                    selected = prefs.defaultColorDepth == StreamColorDepthPreference.BIT10_HDR10,
                    onClick = {
                        val next = if (prefs.defaultColorDepth == StreamColorDepthPreference.BIT10_HDR10) {
                            StreamColorDepthPreference.BIT8
                        } else {
                            StreamColorDepthPreference.BIT10_HDR10
                        }
                        coreBridge.setSessionColorDepth(next)
                    },
                    label = { Text("HDR10 · 实验") },
                )
            }
        }
    }
}

private fun formatBytes(bytes: ULong): String {
    val v = bytes.toDouble()
    return when {
        v >= 1024 * 1024 * 1024 -> String.format(Locale.US, "%.2f GB", v / (1024.0 * 1024.0 * 1024.0))
        v >= 1024 * 1024 -> String.format(Locale.US, "%.1f MB", v / (1024.0 * 1024.0))
        v >= 1024 -> String.format(Locale.US, "%.1f KB", v / 1024.0)
        else -> "$bytes B"
    }
}
