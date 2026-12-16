package com.bugyuan64.telekin.ui.devices

import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Monitor
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.StarBorder
import androidx.compose.material.icons.rounded.SwapHoriz
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import uniffi.telekin_core.FfiHostSummary
import uniffi.telekin_core.FfiSignalingState
import java.util.Locale

private enum class HostFilter(val label: String) {
    ALL("全部"),
    FAVORITES("收藏"),
    ONLINE("在线"),
}

@Composable
fun DevicesScreen(
    coreBridge: CoreBridge,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val user by coreBridge.user.collectAsState()
    val hosts by coreBridge.hosts.collectAsState()
    val signalingState by coreBridge.signalingState.collectAsState()
    val errorMessage by coreBridge.errorMessage.collectAsState()
    val prefs by coreBridge.prefsStore.state.collectAsState()

    var filter by rememberSaveable { mutableStateOf(HostFilter.ALL) }
    var searchQuery by rememberSaveable { mutableStateOf("") }
    var unbindTarget by remember { mutableStateOf<FfiHostSummary?>(null) }
    var forceSwitchTarget by remember { mutableStateOf<FfiHostSummary?>(null) }

    val favoriteIds = prefs.favoriteHostIds
    val recentRank = remember(prefs.recentHostIds) {
        prefs.recentHostIds.withIndex().associate { (index, id) -> id to index }
    }

    val filteredHosts = remember(hosts, filter, searchQuery, favoriteIds, recentRank) {
        val q = searchQuery.trim().lowercase(Locale.ROOT)
        hosts.asSequence()
            .filter { host ->
                when (filter) {
                    HostFilter.ALL -> true
                    HostFilter.FAVORITES -> host.hostId in favoriteIds
                    HostFilter.ONLINE -> host.online
                }
            }
            .filter { host ->
                q.isEmpty() ||
                    host.displayName.lowercase(Locale.ROOT).contains(q) ||
                    host.hostId.lowercase(Locale.ROOT).contains(q)
            }
            .sortedWith(
                compareByDescending<FfiHostSummary> { it.hostId in favoriteIds }
                    .thenByDescending { it.online }
                    .thenBy { recentRank[it.hostId] ?: Int.MAX_VALUE }
                    .thenBy { it.displayName.lowercase(Locale.ROOT) },
            )
            .toList()
    }

    val onlineCount = remember(hosts) { hosts.count { it.online } }
    val favCount = remember(hosts, favoriteIds) { hosts.count { it.hostId in favoriteIds } }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .statusBarsPadding(),
    ) {
        // Top header bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "我的设备",
                    style = MaterialTheme.typography.titleLarge,
                    fontWeight = FontWeight.Bold,
                    color = tokens.textPrimary,
                )
                Spacer(modifier = Modifier.height(2.dp))
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    val (dotColor, statusText) = when (signalingState) {
                        FfiSignalingState.AUTHENTICATED -> tokens.statusOk to "信令在线"
                        FfiSignalingState.CONNECTING,
                        FfiSignalingState.RECONNECTING -> tokens.statusWarn to "信令重连中"
                        FfiSignalingState.ERROR -> tokens.statusDanger to "信令异常"
                        FfiSignalingState.DISCONNECTED -> tokens.textSecondary to "未连接"
                    }
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(dotColor),
                    )
                    Text(
                        text = "$statusText · ${user?.email.orEmpty()}",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            IconButton(onClick = { coreBridge.refreshDevices() }) {
                Icon(
                    imageVector = Icons.Rounded.Refresh,
                    contentDescription = "刷新设备列表",
                    tint = tokens.textPrimary,
                )
            }
        }

        // Error banner
        if (!errorMessage.isNullOrBlank()) {
            Surface(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp),
                shape = RoundedCornerShape(12.dp),
                color = tokens.statusDanger.copy(alpha = 0.14f),
                border = BorderStroke(1.dp, tokens.statusDanger.copy(alpha = 0.4f)),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = errorMessage.orEmpty(),
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.statusDanger,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(
                        onClick = { coreBridge.clearError() },
                        modifier = Modifier.size(28.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "关闭提示",
                            tint = tokens.statusDanger,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }
            }
        }

        // Search field
        OutlinedTextField(
            value = searchQuery,
            onValueChange = { searchQuery = it },
            placeholder = { Text("搜索主机名称或设备 ID") },
            leadingIcon = {
                Icon(
                    imageVector = Icons.Rounded.Search,
                    contentDescription = null,
                    tint = tokens.textSecondary,
                )
            },
            trailingIcon = {
                if (searchQuery.isNotEmpty()) {
                    IconButton(onClick = { searchQuery = "" }) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "清除搜索",
                        )
                    }
                }
            },
            singleLine = true,
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp),
        )

        Spacer(modifier = Modifier.height(10.dp))

        // Filter chips
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            HostFilter.entries.forEach { item ->
                val count = when (item) {
                    HostFilter.ALL -> hosts.size
                    HostFilter.FAVORITES -> favCount
                    HostFilter.ONLINE -> onlineCount
                }
                val selected = filter == item
                FilterChip(
                    selected = selected,
                    onClick = { filter = item },
                    label = { Text("${item.label} ($count)") },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = tokens.accentPrimary.copy(alpha = 0.16f),
                        selectedLabelColor = tokens.accentPrimary,
                    ),
                )
            }
        }

        Spacer(modifier = Modifier.height(6.dp))

        if (filteredHosts.isEmpty()) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(24.dp),
                contentAlignment = Alignment.Center,
            ) {
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = tokens.surface,
                    border = BorderStroke(1.dp, tokens.borderSubtle),
                ) {
                    Column(
                        modifier = Modifier.padding(horizontal = 24.dp, vertical = 28.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Computer,
                            contentDescription = null,
                            tint = tokens.textSecondary,
                            modifier = Modifier.size(40.dp),
                        )
                        Text(
                            text = if (hosts.isEmpty()) "尚未绑定 Windows 主机" else "没有符合条件的设备",
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.textPrimary,
                        )
                        Text(
                            text = if (hosts.isEmpty()) {
                                "请在目标 Windows 电脑上启动 Telekin Host 并登录同一账号。"
                            } else {
                                "尝试切换筛选条件或清除搜索关键字。"
                            },
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.textSecondary,
                        )
                        Spacer(modifier = Modifier.height(4.dp))
                        OutlinedButton(onClick = { coreBridge.refreshDevices() }) {
                            Icon(
                                imageVector = Icons.Rounded.Refresh,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(modifier = Modifier.width(6.dp))
                            Text("立即刷新")
                        }
                    }
                }
            }
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                items(filteredHosts, key = { it.hostId }) { host ->
                    HostDeviceCard(
                        host = host,
                        isFavorite = host.hostId in favoriteIds,
                        onToggleFavorite = { coreBridge.prefsStore.toggleFavoriteHost(host.hostId) },
                        onConnect = {
                            if (host.activeSession) {
                                forceSwitchTarget = host
                            } else {
                                coreBridge.connectToHost(host.hostId, forceSwitch = false)
                            }
                        },
                        onRequestUnbind = { unbindTarget = host },
                    )
                }
            }
        }
    }

    // Unbind confirmation dialog
    unbindTarget?.let { target ->
        AlertDialog(
            onDismissRequest = { unbindTarget = null },
            title = { Text("解绑主机") },
            text = {
                Text("确定要从当前账号解绑「${target.displayName}」吗？解绑后需在被控端重新登录绑定。")
            },
            confirmButton = {
                Button(
                    onClick = {
                        coreBridge.unbindHost(target.hostId)
                        unbindTarget = null
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = tokens.statusDanger),
                ) {
                    Text("确认解绑")
                }
            },
            dismissButton = {
                TextButton(onClick = { unbindTarget = null }) {
                    Text("取消")
                }
            },
        )
    }

    // Busy / Force-switch confirmation dialog
    forceSwitchTarget?.let { target ->
        AlertDialog(
            onDismissRequest = { forceSwitchTarget = null },
            title = { Text("主机正在被占用") },
            text = {
                val clientName = target.activeClientName?.takeIf { it.isNotBlank() } ?: "其他设备"
                Text("「${target.displayName}」当前正由 $clientName 控制。是否强制接管并切换至此设备？")
            },
            confirmButton = {
                Button(
                    onClick = {
                        coreBridge.connectToHost(target.hostId, forceSwitch = true)
                        forceSwitchTarget = null
                    },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = tokens.accentPrimary,
                        contentColor = tokens.accentForeground,
                    ),
                ) {
                    Text("强制接管")
                }
            },
            dismissButton = {
                TextButton(onClick = { forceSwitchTarget = null }) {
                    Text("取消")
                }
            },
        )
    }
}

@Composable
private fun HostDeviceCard(
    host: FfiHostSummary,
    isFavorite: Boolean,
    onToggleFavorite: () -> Unit,
    onConnect: () -> Unit,
    onRequestUnbind: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    val primaryMonitor = remember(host.monitors) {
        host.monitors.firstOrNull { it.primary } ?: host.monitors.firstOrNull()
    }
    val monitorDesc = remember(host.monitors, primaryMonitor) {
        if (host.monitors.isEmpty()) {
            "未上报显示器"
        } else {
            val res = primaryMonitor?.let { "${it.width}×${it.height}" }.orEmpty()
            "${host.monitors.size} 屏 · $res"
        }
    }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(16.dp),
        color = tokens.surface,
        border = BorderStroke(
            width = 1.dp,
            color = if (host.online) tokens.borderSubtle else tokens.borderSubtle.copy(alpha = 0.6f),
        ),
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(10.dp)
                        .clip(CircleShape)
                        .background(if (host.online) tokens.statusOk else tokens.textSecondary.copy(alpha = 0.5f)),
                )
                Spacer(modifier = Modifier.width(10.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = host.displayName.ifBlank { host.hostId },
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                        color = tokens.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = if (host.online) "在线 · 最高 ${host.maxFps} FPS" else "离线",
                        style = MaterialTheme.typography.labelSmall,
                        color = if (host.online) tokens.statusOk else tokens.textSecondary,
                    )
                }
                IconButton(onClick = onToggleFavorite) {
                    Icon(
                        imageVector = if (isFavorite) Icons.Rounded.Star else Icons.Rounded.StarBorder,
                        contentDescription = if (isFavorite) "取消收藏" else "收藏主机",
                        tint = if (isFavorite) tokens.statusWarn else tokens.textSecondary,
                    )
                }
                IconButton(onClick = onRequestUnbind) {
                    Icon(
                        imageVector = Icons.Rounded.DeleteOutline,
                        contentDescription = "解绑主机",
                        tint = tokens.textSecondary,
                    )
                }
            }

            // Metadata row
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Monitor,
                    contentDescription = null,
                    tint = tokens.textSecondary,
                    modifier = Modifier.size(15.dp),
                )
                Text(
                    text = monitorDesc,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.textSecondary,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (host.audioSupported) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.VolumeUp,
                        contentDescription = "支持音频",
                        tint = tokens.textSecondary,
                        modifier = Modifier.size(15.dp),
                    )
                }
                if (host.videoCodecs.isNotEmpty()) {
                    Surface(
                        shape = RoundedCornerShape(6.dp),
                        color = tokens.elevated,
                    ) {
                        Text(
                            text = host.videoCodecs.joinToString("/").uppercase(Locale.ROOT),
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.textSecondary,
                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                }
            }

            // Busy badge if occupied
            if (host.activeSession) {
                Surface(
                    shape = RoundedCornerShape(8.dp),
                    color = tokens.statusWarn.copy(alpha = 0.14f),
                    border = BorderStroke(1.dp, tokens.statusWarn.copy(alpha = 0.4f)),
                ) {
                    Text(
                        text = "正在被 ${host.activeClientName?.takeIf { it.isNotBlank() } ?: "其他设备"} 控制",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.statusWarn,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                    )
                }
            }

            // Connect button
            Button(
                onClick = onConnect,
                enabled = host.online,
                shape = RoundedCornerShape(11.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = if (host.activeSession) tokens.statusWarn else tokens.accentPrimary,
                    contentColor = tokens.accentForeground,
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .height(42.dp),
            ) {
                Icon(
                    imageVector = if (host.activeSession) Icons.Rounded.SwapHoriz else Icons.Rounded.PlayArrow,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = when {
                        !host.online -> "主机离线"
                        host.activeSession -> "接管会话"
                        else -> "连接控制"
                    },
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                )
            }
        }
    }
}
