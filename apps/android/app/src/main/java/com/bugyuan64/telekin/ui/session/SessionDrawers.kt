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
import androidx.compose.material.icons.rounded.Cancel
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.PanTool
import androidx.compose.material.icons.rounded.Monitor
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.UploadFile
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.data.MobileTouchMode
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import uniffi.telekin_core.FfiAgentStepRecord
import uniffi.telekin_core.FfiAgentTaskReport
import uniffi.telekin_core.FfiFileTransferSnapshot
import uniffi.telekin_core.FfiFileTransferStatus
import uniffi.telekin_core.FfiSessionState
import java.util.Locale
import kotlin.math.roundToInt

enum class DrawerTab(val label: String) {
    OPS("操作"),
    DISPLAY("画质/屏幕"),
    CLIPBOARD_FILES("剪贴板/文件"),
    AGENT("Agent"),
}

/**
 * 全屏会话侧边控制抽屉：触控手感 / 完整画质与屏幕控制（含隐私屏、SAS、音频）/
 * 剪贴板与文件传输 / 内置与外部 Agent 操控面板。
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

        Surface(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .fillMaxHeight()
                .fillMaxWidth(0.76f)
                .widthIn(min = 320.dp, max = 480.dp)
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
                        Icon(Icons.Rounded.Close, contentDescription = "关闭控制中心", tint = tokens.textSecondary)
                    }
                }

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
private fun OpsTabContent(
    coreBridge: CoreBridge,
    floatingMouseVisible: Boolean,
    onToggleFloatingMouse: (Boolean) -> Unit,
) {
    val tokens = TelekinTheme.tokens
    val prefs by coreBridge.prefsStore.state.collectAsState()

    Text(
        text = "触控模式",
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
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
                    textAlign = TextAlign.Center,
                )
            }
        }
    }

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
private fun DisplayTabContent(coreBridge: CoreBridge) {
    val tokens = TelekinTheme.tokens
    val streamOpts by coreBridge.currentStreamOptions.collectAsState()
    val hostInfo by coreBridge.hostInfo.collectAsState()
    val featureState by coreBridge.featureState.collectAsState()
    val prefs by coreBridge.prefsStore.state.collectAsState()

    QualityControls(coreBridge = coreBridge)

    HorizontalDivider(color = tokens.borderSubtle)

    val monitors = hostInfo?.monitors.orEmpty()
    if (monitors.isNotEmpty()) {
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
                    border = BorderStroke(1.dp, if (isSelected) tokens.accentPrimary else tokens.borderSubtle),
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
        HorizontalDivider(color = tokens.borderSubtle)
    }

    DrawerSwitchRow(
        title = "接收远端声音",
        subtitle = "48kHz 立体声 Opus 低延迟音频",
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
        OutlinedButton(
            onClick = { coreBridge.sendSas() },
            enabled = featureState?.sasSupported != false,
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.weight(1f),
        ) {
            Icon(Icons.Rounded.Security, contentDescription = null, modifier = Modifier.size(16.dp))
            Spacer(modifier = Modifier.width(5.dp))
            Text("Ctrl+Alt+Del", maxLines = 1)
        }
        OutlinedButton(
            onClick = { coreBridge.requestKeyframe() },
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.weight(1f),
        ) {
            Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
            Spacer(modifier = Modifier.width(5.dp))
            Text("请求关键帧", maxLines = 1)
        }
    }

    val featureDetails = buildList {
        featureState?.activeTransport?.takeIf { it.isNotBlank() }?.let { add("传输 $it") }
        featureState?.capturePixelFormat?.takeIf { it.isNotBlank() }?.let { add("采集 $it") }
        featureState?.inputBackend?.takeIf { it.isNotBlank() }?.let { add("输入 $it") }
        featureState?.primaryGpu?.takeIf { it.isNotBlank() }?.let { add("GPU $it") }
    }
    if (featureDetails.isNotEmpty()) {
        Surface(
            shape = RoundedCornerShape(10.dp),
            color = tokens.elevated,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(
                text = "主机管线：" + featureDetails.joinToString(" · "),
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
                modifier = Modifier.padding(10.dp),
            )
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
                maxLines = 5,
                overflow = TextOverflow.Ellipsis,
            )
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                OutlinedButton(
                    onClick = {
                        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                        cm?.setPrimaryClip(ClipData.newPlainText("Telekin", remoteClipboard))
                        feedbackHint = "已复制到手机剪贴板"
                    },
                    enabled = remoteClipboard.isNotEmpty(),
                    shape = RoundedCornerShape(8.dp),
                ) {
                    Icon(Icons.Rounded.ContentCopy, contentDescription = null, modifier = Modifier.size(15.dp))
                    Spacer(modifier = Modifier.width(5.dp))
                    Text("复制到本机")
                }
            }
        }
    }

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
                if (!clipText.isNullOrEmpty()) outboundText = clipText
            },
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.weight(1f),
        ) {
            Icon(Icons.Rounded.ContentPaste, contentDescription = null, modifier = Modifier.size(16.dp))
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
            Icon(Icons.Rounded.ContentPaste, contentDescription = null, modifier = Modifier.size(16.dp))
            Spacer(modifier = Modifier.width(5.dp))
            Text("发送剪贴板")
        }
    }
    if (!feedbackHint.isNullOrBlank()) {
        Text(text = feedbackHint.orEmpty(), style = MaterialTheme.typography.labelSmall, color = tokens.statusOk)
    }

    HorizontalDivider(color = tokens.borderSubtle)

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
        Icon(Icons.Rounded.UploadFile, contentDescription = null, modifier = Modifier.size(18.dp))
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
                    IconButton(onClick = onCancel, modifier = Modifier.size(28.dp)) {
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
    var apiKey by rememberSaveable { mutableStateOf("") }
    var formHint by remember { mutableStateOf<String?>(null) }

    val connected = sessionState == FfiSessionState.CONNECTED
    val mode = ownership?.mode ?: "unowned"
    val busy = mode == "builtin_agent" || mode == "external_agent"
    val paused = ownership?.agentPaused == true
    val externalAllowed = (ownership?.externalAgentAllowed == true) && !paused
    val stepLimit = maxStepsDraft.toIntOrNull()
    val canStart = connected && !busy && goal.trim().isNotEmpty() && stepLimit != null && stepLimit in 1..50

    Text(
        text = "控制权与人工接管",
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
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = when {
                        busy -> tokens.statusWarn.copy(alpha = 0.16f)
                        mode == "human" -> tokens.statusOk.copy(alpha = 0.16f)
                        else -> tokens.surface
                    },
                ) {
                    Text(
                        text = agentOwnershipLabel(mode),
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                        style = MaterialTheme.typography.labelSmall,
                        color = when {
                            busy -> tokens.statusWarn
                            mode == "human" -> tokens.statusOk
                            else -> tokens.textSecondary
                        },
                    )
                }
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
                Button(
                    onClick = { coreBridge.requestHumanTakeover() },
                    enabled = connected,
                    shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = tokens.accentPrimary,
                        contentColor = tokens.accentForeground,
                    ),
                ) {
                    Icon(Icons.Rounded.PanTool, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("立即接管控制权")
                }
            }
            HorizontalDivider(color = tokens.borderSubtle)
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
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
                OutlinedButton(
                    onClick = { coreBridge.setExternalAgentAllowed(!externalAllowed) },
                    enabled = connected && ownership != null,
                    shape = RoundedCornerShape(10.dp),
                ) {
                    Text(
                        when {
                            paused -> "恢复外部 MCP 权限"
                            externalAllowed -> "禁止外部 MCP"
                            else -> "允许外部 MCP"
                        },
                    )
                }
            }
        }
    }

    Text(
        text = "派发内置 Agent 任务",
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
        color = tokens.textPrimary,
    )
    OutlinedTextField(
        value = goal,
        onValueChange = { goal = it },
        label = { Text("任务目标") },
        placeholder = { Text("描述希望 Agent 在远程桌面完成的任务") },
        minLines = 3,
        maxLines = 5,
        modifier = Modifier.fillMaxWidth(),
    )
    Text(
        text = "观测模式",
        style = MaterialTheme.typography.bodyMedium,
        color = tokens.textPrimary,
    )
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        listOf(
            "auto" to "自动选择",
            "hybrid" to "控件树与视觉",
            "ui_tree_only" to "仅控件树",
            "vision_only" to "仅视觉",
        ).forEach { (value, label) ->
            FilterChip(
                selected = observeMode == value,
                onClick = { observeMode = value },
                label = { Text(label) },
            )
        }
    }
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        OutlinedTextField(
            value = maxStepsDraft,
            onValueChange = { raw -> maxStepsDraft = raw.filter(Char::isDigit).take(2) },
            label = { Text("最大步数 1-50") },
            singleLine = true,
            modifier = Modifier.weight(1f),
        )
        Column(modifier = Modifier.weight(1f)) {
            Text("试运行（仅观测和规划）", style = MaterialTheme.typography.bodySmall, color = tokens.textPrimary)
            Switch(checked = dryRun, onCheckedChange = { dryRun = it })
        }
    }
    TextButton(onClick = { apiOverrideOpen = !apiOverrideOpen }) {
        Text(if (apiOverrideOpen) "收起 API 设置（可选）" else "展开 API 设置（可选）")
    }
    if (apiOverrideOpen) {
        OutlinedTextField(
            value = apiBaseUrl,
            onValueChange = { apiBaseUrl = it },
            label = { Text("Base URL") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = model,
            onValueChange = { model = it },
            label = { Text("Model") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = apiKey,
            onValueChange = { apiKey = it },
            label = { Text("API Key（不落盘）") },
            singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            modifier = Modifier.fillMaxWidth(),
        )
    }
    if (busy) {
        Text(
            text = "人工、内置 Agent 与外部 MCP 同时只能有一方控制桌面。请先接管或等待当前任务结束。",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.statusWarn,
        )
    }
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Button(
            onClick = {
                val steps = stepLimit ?: return@Button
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
            shape = RoundedCornerShape(10.dp),
            colors = ButtonDefaults.buttonColors(
                containerColor = tokens.accentPrimary,
                contentColor = tokens.accentForeground,
            ),
            modifier = Modifier.weight(1f),
        ) {
            Text("开始任务")
        }
        if (mode == "builtin_agent") {
            OutlinedButton(
                onClick = { coreBridge.cancelBuiltinAgent(ownership?.activeTaskId) },
                enabled = connected,
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier.weight(1f),
            ) {
                Text("取消任务")
            }
        }
    }
    formHint?.let { hint ->
        Text(text = hint, style = MaterialTheme.typography.labelSmall, color = tokens.statusOk)
    }

    HorizontalDivider(color = tokens.borderSubtle)
    AgentProgressCard(report = agentTask)

    HorizontalDivider(color = tokens.borderSubtle)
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
    Text(
        text = "任务进度",
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
        color = tokens.textPrimary,
    )
    if (report == null) {
        Text(
            text = "暂无 Agent 任务",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.textSecondary,
        )
        return
    }
    val progress = report.progressPercent.toInt().coerceIn(0, 100)
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = tokens.elevated,
        border = BorderStroke(1.dp, tokens.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            AgentBadges(report)
            if (report.goal.isNotBlank()) {
                Text(text = report.goal, style = MaterialTheme.typography.bodyMedium, color = tokens.textPrimary)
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
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.accentPrimary,
                )
            }
            LinearProgressIndicator(
                progress = { progress / 100f },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(6.dp)
                    .clip(RoundedCornerShape(3.dp)),
                color = tokens.accentPrimary,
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
                HorizontalDivider(color = tokens.borderSubtle)
                steps.forEach { step ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = "${step.stepIndex}",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.accentPrimary,
                            modifier = Modifier.width(20.dp),
                        )
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = step.actionSummary.ifBlank { step.actionKind },
                                style = MaterialTheme.typography.labelSmall,
                                fontWeight = FontWeight.Medium,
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
}

@Composable
private fun AgentSummaryCard(agentTask: FfiAgentTaskReport?, recentTasks: List<FfiAgentTaskReport>) {
    val tokens = TelekinTheme.tokens
    Text(
        text = "操控总结",
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
        color = tokens.textPrimary,
    )
    val latestFinished = recentTasks.firstOrNull()
    val report = agentTask ?: latestFinished
    val summaryReport = if (report != null && (report.status == "running" || report.status == "idle")) {
        latestFinished
    } else {
        report
    }
    if (summaryReport == null) {
        Text(
            text = "任务结束后将在此显示总结。",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.textSecondary,
        )
        return
    }
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = tokens.elevated,
        border = BorderStroke(1.dp, tokens.borderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            AgentBadges(summaryReport)
            Text(
                text = summaryReport.summary?.takeIf { it.isNotBlank() }
                    ?: summaryReport.lastError?.takeIf { it.isNotBlank() }
                    ?: "任务结束后将在此显示总结。",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.textPrimary,
            )
        }
    }
    if (recentTasks.isNotEmpty()) {
        Text(
            text = "近期任务",
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = tokens.textPrimary,
        )
        recentTasks.take(5).forEach { task ->
            Surface(
                shape = RoundedCornerShape(10.dp),
                color = tokens.elevated,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier.padding(10.dp),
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
}

@Composable
private fun AgentBadges(report: FfiAgentTaskReport) {
    val tokens = TelekinTheme.tokens
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        Surface(
            shape = RoundedCornerShape(999.dp),
            color = tokens.accentPrimary.copy(alpha = 0.14f),
        ) {
            Text(
                text = agentSourceLabel(report.source),
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                style = MaterialTheme.typography.labelSmall,
                color = tokens.accentPrimary,
            )
        }
        val statusColor = when (report.status) {
            "completed" -> tokens.statusOk
            "failed" -> tokens.statusDanger
            "interrupted_by_human" -> tokens.statusWarn
            "running" -> tokens.accentPrimary
            else -> tokens.textSecondary
        }
        Surface(
            shape = RoundedCornerShape(999.dp),
            color = statusColor.copy(alpha = 0.14f),
        ) {
            Text(
                text = agentStatusLabel(report.status),
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                style = MaterialTheme.typography.labelSmall,
                color = statusColor,
            )
        }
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
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                color = if (enabled) tokens.textPrimary else tokens.textSecondary,
            )
            Text(text = subtitle, style = MaterialTheme.typography.labelSmall, color = tokens.textSecondary)
        }
        Switch(checked = checked, enabled = enabled, onCheckedChange = onCheckedChange)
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
                color = tokens.textPrimary,
                modifier = Modifier.weight(1f),
            )
            Text(
                text = String.format(Locale.US, "%.2f", value),
                style = MaterialTheme.typography.labelSmall,
                color = tokens.textSecondary,
            )
        }
        Slider(value = value, onValueChange = onChange, valueRange = range)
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
