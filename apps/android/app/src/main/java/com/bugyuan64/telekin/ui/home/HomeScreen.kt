package com.bugyuan64.telekin.ui.home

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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.data.BoundHostInfo
import com.bugyuan64.telekin.ui.theme.TelekinTheme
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
            .background(tokens.canvas),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 20.dp, vertical = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "Telekin",
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold,
                    color = tokens.textPrimary,
                )
                Text(
                    text = "扫描电脑二维码绑定，点击进入远程桌面",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.textSecondary,
                )
            }
            Button(
                onClick = onScanQr,
                shape = RoundedCornerShape(12.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = tokens.accentPrimary,
                    contentColor = tokens.accentForeground,
                ),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.QrCodeScanner,
                    contentDescription = "扫码绑定",
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text("扫码绑定", maxLines = 1)
            }
        }

        if (!errorMessage.isNullOrBlank()) {
            Surface(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp),
                shape = RoundedCornerShape(12.dp),
                color = tokens.statusDanger.copy(alpha = 0.12f),
                border = BorderStroke(1.dp, tokens.statusDanger.copy(alpha = 0.5f)),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = errorMessage.orEmpty(),
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.statusDanger,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = { coreBridge.clearError() }) { Text("关闭") }
                }
            }
            Spacer(modifier = Modifier.height(8.dp))
        }

        if (bindings.isEmpty()) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(24.dp),
                contentAlignment = Alignment.Center,
            ) {
                Surface(
                    shape = RoundedCornerShape(20.dp),
                    color = tokens.surface,
                    border = BorderStroke(1.dp, tokens.borderSubtle),
                ) {
                    Column(
                        modifier = Modifier.padding(horizontal = 24.dp, vertical = 28.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .size(64.dp)
                                .background(tokens.accentPrimary.copy(alpha = 0.14f), RoundedCornerShape(18.dp)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.QrCodeScanner,
                                contentDescription = null,
                                tint = tokens.accentPrimary,
                                modifier = Modifier.size(34.dp),
                            )
                        }
                        Text(
                            text = "还没有绑定的电脑",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = tokens.textPrimary,
                        )
                        Text(
                            text = "在 Windows 电脑上启动 Telekin 被控端并显示二维码，然后用本机扫描二维码完成绑定。绑定信息只保存在这台手机上。",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.textSecondary,
                            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                        )
                        Button(
                            onClick = onScanQr,
                            shape = RoundedCornerShape(12.dp),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = tokens.accentPrimary,
                                contentColor = tokens.accentForeground,
                            ),
                        ) {
                            Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(modifier = Modifier.width(6.dp))
                            Text("扫描电脑二维码")
                        }
                    }
                }
            }
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 4.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                items(bindings, key = { it.hostId }) { binding ->
                    BoundHostCard(
                        binding = binding,
                        onEnter = { onEnterBinding(binding) },
                        onUnbind = { pendingUnbind = binding },
                    )
                }
            }
        }
    }

    pendingUnbind?.let { target ->
        AlertDialog(
            onDismissRequest = { pendingUnbind = null },
            title = { Text("解除绑定") },
            text = { Text("确定要移除已绑定的电脑「${target.hostName}」吗？移除后需要重新扫描电脑二维码才能连接。") },
            confirmButton = {
                Button(
                    onClick = {
                        pendingUnbind = null
                        coreBridge.unbindBinding(target)
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = tokens.statusDanger),
                ) { Text("解除绑定") }
            },
            dismissButton = {
                TextButton(onClick = { pendingUnbind = null }) { Text("取消") }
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
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(16.dp),
        color = tokens.surface,
        border = BorderStroke(1.dp, tokens.borderSubtle),
    ) {
        Column(modifier = Modifier.padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(
                    modifier = Modifier
                        .size(44.dp)
                        .background(tokens.accentPrimary.copy(alpha = 0.14f), RoundedCornerShape(12.dp)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Rounded.Computer, contentDescription = null, tint = tokens.accentPrimary)
                }
                Spacer(modifier = Modifier.width(12.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = binding.hostName,
                        style = MaterialTheme.typography.titleMedium,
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
                }
                IconButton(onClick = onUnbind) {
                    Icon(Icons.Rounded.DeleteOutline, contentDescription = "解除绑定", tint = tokens.textSecondary)
                }
            }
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
            )
            Spacer(modifier = Modifier.height(12.dp))
            Button(
                onClick = onEnter,
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(12.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = tokens.accentPrimary,
                    contentColor = tokens.accentForeground,
                ),
            ) {
                Text("进入")
            }
        }
    }
}
