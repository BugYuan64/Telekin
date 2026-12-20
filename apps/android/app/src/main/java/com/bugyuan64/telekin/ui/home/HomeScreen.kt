package com.bugyuan64.telekin.ui.home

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
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.data.BoundHostInfo
import com.bugyuan64.telekin.ui.theme.InkButton
import com.bugyuan64.telekin.ui.theme.InkButtonStyle
import com.bugyuan64.telekin.ui.theme.InkCard
import com.bugyuan64.telekin.ui.theme.InkDivider
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkIconButton
import com.bugyuan64.telekin.ui.theme.InkReveal
import com.bugyuan64.telekin.ui.theme.InkTitle
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.SquiggleLine
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import com.bugyuan64.telekin.ui.theme.paperDots
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** 首页：本机保存的已绑定 Windows 电脑列表与扫码绑定入口。 */
@Composable
fun HomeScreen(
    coreBridge: CoreBridge,
    onScanQr: () -> Unit,
    onEnterBinding: (BoundHostInfo) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val bindings by coreBridge.bindings.collectAsState()
    val errorMessage by coreBridge.errorMessage.collectAsState()
    var pendingUnbind by remember { mutableStateOf<BoundHostInfo?>(null) }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .paperDots(tokens.textPrimary, alpha = if (tokens.isDark) 0.05f else 0.07f),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 20.dp, end = 20.dp, top = 18.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    InkIcon(
                        icon = LucideIcons.Sparkles,
                        contentDescription = null,
                        tint = tokens.accentPrimary,
                        size = 21.dp,
                    )
                    Text(
                        text = "Telekin",
                        style = MaterialTheme.typography.headlineMedium,
                        fontWeight = FontWeight.Bold,
                        color = tokens.textPrimary,
                    )
                }
                SquiggleLine(
                    modifier = Modifier
                        .width(84.dp)
                        .height(6.dp),
                    color = tokens.accentPrimary,
                )
                Spacer(modifier = Modifier.height(4.dp))
                Text(
                    text = "扫描电脑二维码绑定，点击进入远程桌面",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textSecondary,
                )
            }
            InkButton(
                text = "扫码绑定",
                onClick = onScanQr,
                icon = LucideIcons.ScanLine,
                seed = 2,
            )
        }

        if (!errorMessage.isNullOrBlank()) {
            InkReveal(index = 0) {
                InkCard(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp),
                    seed = 17,
                    color = tokens.elevated,
                    contentPadding = PaddingValues(start = 12.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        InkIcon(
                            icon = LucideIcons.CircleExclamationPoint,
                            contentDescription = null,
                            tint = tokens.accentPrimary,
                            size = 20.dp,
                        )
                        Text(
                            text = errorMessage.orEmpty(),
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.textPrimary,
                            modifier = Modifier.weight(1f),
                        )
                        InkIconButton(
                            icon = LucideIcons.X,
                            contentDescription = "关闭错误提示",
                            onClick = { coreBridge.clearError() },
                            tint = tokens.textSecondary,
                            size = 36.dp,
                        )
                    }
                }
            }
            Spacer(modifier = Modifier.height(4.dp))
        }

        if (bindings.isEmpty()) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 22.dp, vertical = 12.dp),
                contentAlignment = Alignment.Center,
            ) {
                InkReveal(index = 1) {
                    InkCard(
                        modifier = Modifier.fillMaxWidth(),
                        seed = 5,
                        contentPadding = PaddingValues(horizontal = 24.dp, vertical = 30.dp),
                    ) {
                        Column(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(94.dp)
                                    .inkSurface(
                                        fill = tokens.elevated,
                                        borderColor = tokens.textPrimary,
                                        borderWidth = 2.4.dp,
                                        radius = 32.dp,
                                        seed = 9,
                                    ),
                                contentAlignment = Alignment.Center,
                            ) {
                                InkIcon(
                                    icon = LucideIcons.MonitorSmartphone,
                                    contentDescription = null,
                                    tint = tokens.accentPrimary,
                                    size = 46.dp,
                                )
                                Box(
                                    modifier = Modifier
                                        .align(Alignment.BottomEnd)
                                        .offset(x = 4.dp, y = 4.dp)
                                        .size(32.dp)
                                        .background(tokens.surface),
                                )
                                InkIcon(
                                    icon = LucideIcons.QrCode,
                                    contentDescription = null,
                                    tint = tokens.textPrimary,
                                    size = 28.dp,
                                    modifier = Modifier
                                        .align(Alignment.BottomEnd)
                                        .offset(x = 2.dp, y = 2.dp),
                                )
                            }
                            Spacer(modifier = Modifier.height(2.dp))
                            Text(
                                text = "还没有绑定的电脑",
                                style = MaterialTheme.typography.headlineSmall,
                                color = tokens.textPrimary,
                                textAlign = TextAlign.Center,
                            )
                            Text(
                                text = "在 Windows 电脑上启动 Telekin 被控端并显示二维码，然后用本机扫描二维码完成绑定。绑定信息只保存在这台手机上。",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.textSecondary,
                                textAlign = TextAlign.Center,
                            )
                            Spacer(modifier = Modifier.height(4.dp))
                            InkButton(
                                text = "扫描电脑二维码",
                                onClick = onScanQr,
                                icon = LucideIcons.QrCode,
                                modifier = Modifier.fillMaxWidth(),
                                seed = 6,
                            )
                        }
                    }
                }
            }
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 6.dp, bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                itemsIndexed(bindings, key = { _, item -> item.hostId }) { index, binding ->
                    InkReveal(index = index + 1) {
                        BoundHostCard(
                            binding = binding,
                            onEnter = { onEnterBinding(binding) },
                            onUnbind = { pendingUnbind = binding },
                        )
                    }
                }
            }
        }
    }

    pendingUnbind?.let { target ->
        AlertDialog(
            onDismissRequest = { pendingUnbind = null },
            containerColor = tokens.surface,
            titleContentColor = tokens.textPrimary,
            textContentColor = tokens.textSecondary,
            shape = MaterialTheme.shapes.extraLarge,
            tonalElevation = 0.dp,
            title = {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    InkIcon(
                        icon = LucideIcons.Trash,
                        contentDescription = null,
                        tint = tokens.accentPrimary,
                        size = 22.dp,
                    )
                    Text(
                        text = "解除绑定",
                        style = MaterialTheme.typography.headlineSmall,
                        color = tokens.textPrimary,
                    )
                }
            },
            text = {
                Text(
                    text = "确定要移除已绑定的电脑「${target.hostName}」吗？移除后需要重新扫描电脑二维码才能连接。",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.textSecondary,
                )
            },
            confirmButton = {
                InkButton(
                    text = "解除绑定",
                    onClick = {
                        pendingUnbind = null
                        coreBridge.unbindBinding(target)
                    },
                    icon = LucideIcons.Trash,
                    seed = 91,
                )
            },
            dismissButton = {
                InkButton(
                    text = "取消",
                    onClick = { pendingUnbind = null },
                    style = InkButtonStyle.Secondary,
                    seed = 92,
                )
            },
        )
    }
}

@Composable
private fun BoundHostCard(
    binding: BoundHostInfo,
    onEnter: () -> Unit,
    onUnbind: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    val pairedText = remember(binding.pairedAtMs) {
        if (binding.pairedAtMs <= 0L) "" else SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.getDefault()).format(Date(binding.pairedAtMs))
    }
    InkCard(
        modifier = Modifier.fillMaxWidth(),
        seed = binding.hostId.hashCode(),
        contentPadding = PaddingValues(16.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(48.dp)
                    .inkSurface(
                        fill = tokens.elevated,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.2.dp,
                        radius = 16.dp,
                        seed = 13,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                InkIcon(
                    icon = LucideIcons.Monitor,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    size = 24.dp,
                )
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = binding.hostName,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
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
            }
            InkIconButton(
                icon = LucideIcons.Trash,
                contentDescription = "解除绑定",
                onClick = onUnbind,
                tint = tokens.textSecondary,
                bordered = true,
                size = 40.dp,
            )
        }
        Spacer(modifier = Modifier.height(12.dp))
        InkDivider(color = tokens.textPrimary.copy(alpha = 0.2f))
        Spacer(modifier = Modifier.height(10.dp))
        Text(
            text = buildString {
                if (binding.hostFingerprint.isNotBlank()) append("电脑公钥指纹 ${binding.hostFingerprint}")
                if (pairedText.isNotBlank()) {
                    if (isNotEmpty()) append(" · ")
                    append("绑定于 $pairedText")
                }
            },
            style = MaterialTheme.typography.labelSmall,
            color = tokens.textSecondary,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(modifier = Modifier.height(14.dp))
        InkButton(
            text = "进入远程桌面",
            onClick = onEnter,
            icon = LucideIcons.ArrowRight,
            modifier = Modifier.fillMaxWidth(),
            seed = 31,
        )
    }
}
