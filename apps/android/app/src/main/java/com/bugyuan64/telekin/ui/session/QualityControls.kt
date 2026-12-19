package com.bugyuan64.telekin.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.data.PrefsSnapshot
import com.bugyuan64.telekin.media.MIME_VIDEO_AV1
import com.bugyuan64.telekin.media.MIME_VIDEO_AVC
import com.bugyuan64.telekin.media.MIME_VIDEO_HEVC
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.media.QualityTier
import com.bugyuan64.telekin.media.StreamChromaPreference
import com.bugyuan64.telekin.media.StreamCodecPreference
import com.bugyuan64.telekin.media.StreamColorDepthPreference
import com.bugyuan64.telekin.media.SupportedCodecsSummary
import com.bugyuan64.telekin.media.summarizeSupportedCodecs
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import java.util.Locale
import kotlin.math.roundToInt

/**
 * 画质与帧率完整控制面板：档位、15~120 FPS 滑块、自动/自定义码率、分辨率覆盖、
 * 显示器解码能力钳制提示，以及 H.265 / AV1 / 4:4:4 / HDR10 高级编码选项。
 */
@Composable
fun QualityControls(
    coreBridge: CoreBridge,
    modifier: Modifier = Modifier,
) {
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val summary by coreBridge.deviceCodecSummary.collectAsState()
    val clampNotice by coreBridge.streamClampNotice.collectAsState()
    StreamQualityControls(
        coreBridge = coreBridge,
        prefs = prefs,
        summary = summary ?: summarizeSupportedCodecs(emptyList()),
        clampNotice = clampNotice,
        modifier = modifier,
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun StreamQualityControls(
    coreBridge: CoreBridge,
    prefs: PrefsSnapshot,
    summary: SupportedCodecsSummary,
    clampNotice: String?,
    modifier: Modifier = Modifier,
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

    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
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
                    modifier = Modifier.weight(1f),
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
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = notice,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.statusWarn,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = { coreBridge.dismissStreamClampNotice() }) {
                        Text("知道了")
                    }
                }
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

        Text(
            text = "当前生效：${prefs.defaultCodec.displayLabel} · ${prefs.defaultChroma.displayLabel} · " +
                "${prefs.defaultColorDepth.displayLabel} · ${clamp.effectiveFps} FPS · " +
                "${String.format(Locale.US, "%.1f", effectiveBitrate / 1000.0)} Mbps" +
                (clamp.effectiveWidth.takeIf { it > 0 }?.let { " · ≤${it}px" } ?: " · 原生分辨率"),
            style = MaterialTheme.typography.labelSmall,
            color = tokens.textSecondary,
        )

        TextButton(onClick = { advancedOpen = !advancedOpen }, modifier = Modifier.fillMaxWidth()) {
            Text(if (advancedOpen) "收起高级设置" else "高级设置")
        }
        if (advancedOpen) {
            val currentWidthCapFps = summary.maxFpsForWidth(activeCodecMime, prefs.defaultMaxWidth)
            QualitySwitchRow(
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
            QualitySwitchRow(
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

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.End,
        ) {
            TextButton(
                onClick = { coreBridge.resetStreamDefaults() },
            ) { Text("恢复默认画质") }
        }
    }
}

@Composable
private fun QualitySwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(text = title, style = MaterialTheme.typography.bodyMedium, color = tokens.textPrimary)
            Text(text = subtitle, style = MaterialTheme.typography.labelSmall, color = tokens.textSecondary)
        }
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}
