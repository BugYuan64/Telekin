package com.bugyuan64.telekin.ui.session

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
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
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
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
import com.bugyuan64.telekin.ui.theme.InkButton
import com.bugyuan64.telekin.ui.theme.InkButtonStyle
import com.bugyuan64.telekin.ui.theme.InkDivider
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkSwitch
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import java.util.Locale
import kotlin.math.roundToInt

/**
 * 画质与帧率完整控制面板：档位、15~120 FPS 滑块、自动/自定义码率、分辨率覆盖、
 * 显示器解码能力钳制提示，以及 H.265 / AV1 / 4:4:4 / HDR10 高级编码选项。
 * 视觉：纸面墨线手绘控件 + 唯一亮蓝选中态，扁平无阴影。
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
    var fpsDraft by remember(prefs.defaultFps, maxFps) {
        mutableStateOf(prefs.defaultFps.coerceIn(QualityMath.FPS_MIN, maxFps))
    }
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
    val sliderColors = SliderDefaults.colors(
        thumbColor = tokens.accentPrimary,
        activeTrackColor = tokens.accentPrimary,
        inactiveTrackColor = tokens.textPrimary.copy(alpha = 0.16f),
        activeTickColor = Color.Transparent,
        inactiveTickColor = Color.Transparent,
    )

    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        prefs.streamConfigMigrationNotice?.let { notice ->
            QualityNotice(
                text = notice,
                icon = LucideIcons.Info,
                onDismiss = { coreBridge.dismissStreamMigrationNotice() },
            )
        }

        QualitySectionLabel(icon = LucideIcons.SlidersHorizontal, text = "画质")
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            QualityTier.entries.forEach { tier ->
                InkChoiceChip(
                    label = tier.label,
                    selected = prefs.qualityTier == tier,
                    onClick = { coreBridge.setSessionQualityTier(tier) },
                    modifier = Modifier.weight(1f),
                )
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            QualitySectionLabel(icon = LucideIcons.Zap, text = "帧率")
            Text(
                text = if (clamp.fpsClamped) {
                    "${fpsDraft}fps → 实际 ${clamp.effectiveFps}fps"
                } else {
                    "${fpsDraft}fps"
                },
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.Bold,
                color = if (clamp.fpsClamped) tokens.textPrimary else tokens.accentPrimary,
            )
        }
        Slider(
            value = fpsDraft.toFloat(),
            onValueChange = { raw ->
                fpsDraft = ((raw / QualityMath.FPS_STEP).roundToInt() * QualityMath.FPS_STEP)
                    .coerceIn(QualityMath.FPS_MIN, maxFps)
            },
            onValueChangeFinished = { coreBridge.setSessionFps(fpsDraft) },
            valueRange = QualityMath.FPS_MIN.toFloat()..maxFps.toFloat(),
            steps = ((maxFps - QualityMath.FPS_MIN) / QualityMath.FPS_STEP) - 1,
            colors = sliderColors,
        )
        displayClampNotice?.let { notice ->
            QualityNotice(
                text = notice,
                icon = LucideIcons.CircleExclamationPoint,
                onDismiss = { coreBridge.dismissStreamClampNotice() },
            )
        }

        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(modifier = Modifier.weight(1f)) {
                QualitySectionLabel(icon = LucideIcons.Signal, text = "目标码率")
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
                InkActionText(text = "恢复自动", onClick = { coreBridge.setSessionCustomBitrate(null) })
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

        InkButton(
            text = if (advancedOpen) "收起高级设置" else "高级设置",
            onClick = { advancedOpen = !advancedOpen },
            icon = if (advancedOpen) LucideIcons.ChevronUp else LucideIcons.ChevronDown,
            style = InkButtonStyle.Secondary,
            modifier = Modifier.fillMaxWidth(),
            seed = 15,
        )
        AnimatedVisibility(
            visible = advancedOpen,
            enter = fadeIn(tween(180)) + expandVertically(tween(200, easing = FastOutSlowInEasing)),
            exit = fadeOut(tween(140)) + shrinkVertically(tween(180, easing = FastOutSlowInEasing)),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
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
                var bitrateDraft by remember(customBitrate) {
                    mutableStateOf(customBitrate ?: effectiveBitrate)
                }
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
                        value = bitrateDraft.toFloat().coerceIn(300f, 50_000f),
                        onValueChange = { raw ->
                            bitrateDraft = ((raw / 100f).roundToInt() * 100).coerceIn(300, 50_000)
                        },
                        onValueChangeFinished = {
                            coreBridge.setSessionCustomBitrate(bitrateDraft)
                        },
                        valueRange = 300f..50_000f,
                        modifier = Modifier.fillMaxWidth(),
                        colors = sliderColors,
                    )
                }

                QualitySwitchRow(
                    title = "实验性 10-bit HDR10",
                    subtitle = "当前实现为 8-bit SDR 转 10-bit + BT.2020/PQ 标签；部分设备可能偏色或黑屏，可随时关闭回退 SDR",
                    checked = prefs.experimentalHdr10Enabled,
                    onCheckedChange = { coreBridge.setExperimentalHdr10Enabled(it) },
                )

                Text(
                    text = "自定义最大宽度覆盖",
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.textPrimary,
                )
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    listOf<Pair<Int?, String>>(
                        null to "跟随画质",
                        1280 to "720p",
                        1920 to "1080p",
                        2560 to "2K",
                        0 to "原画",
                    ).forEach { (width, label) ->
                        InkChoiceChip(
                            label = label,
                            selected = prefs.customMaxWidth == width,
                            onClick = { coreBridge.setSessionCustomMaxWidth(width) },
                        )
                    }
                }

                InkDivider(color = tokens.textPrimary.copy(alpha = 0.22f))
                InkButton(
                    text = if (codecOpen) "收起高级编码（实验）" else "高级编码（实验）",
                    onClick = { codecOpen = !codecOpen },
                    icon = if (codecOpen) LucideIcons.ChevronUp else LucideIcons.ChevronDown,
                    style = InkButtonStyle.Ghost,
                    modifier = Modifier.fillMaxWidth(),
                    seed = 16,
                )
                AnimatedVisibility(
                    visible = codecOpen,
                    enter = fadeIn(tween(180)) + expandVertically(tween(200, easing = FastOutSlowInEasing)),
                    exit = fadeOut(tween(140)) + shrinkVertically(tween(180, easing = FastOutSlowInEasing)),
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            InkIcon(
                                icon = LucideIcons.Info,
                                contentDescription = null,
                                tint = tokens.textSecondary,
                                size = 14.dp,
                            )
                            Text(
                                text = "默认 H.264 硬解；以下选项为实验能力，仅在设备硬件支持时开放",
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.textSecondary,
                            )
                        }
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            val codecs = buildList {
                                add(StreamCodecPreference.H264 to "H.264")
                                if (summary.hasHardwareHevc) add(StreamCodecPreference.H265 to "HEVC · 实验")
                                if (summary.hasHardwareAv1) add(StreamCodecPreference.AV1 to "AV1 · 实验")
                            }
                            codecs.forEach { (codec, label) ->
                                InkChoiceChip(
                                    label = label,
                                    selected = prefs.defaultCodec == codec,
                                    onClick = { coreBridge.setSessionCodec(codec) },
                                )
                            }
                        }
                        if (summary.supportsYuv444) {
                            InkChoiceChip(
                                label = "4:4:4 · 实验",
                                selected = prefs.defaultChroma == StreamChromaPreference.YUV444,
                                onClick = {
                                    val next = if (prefs.defaultChroma == StreamChromaPreference.YUV444) {
                                        StreamChromaPreference.YUV420
                                    } else {
                                        StreamChromaPreference.YUV444
                                    }
                                    coreBridge.setSessionChroma(next)
                                },
                            )
                        }
                        if (summary.supports10Bit && summary.displaySupportsHdr10 &&
                            prefs.experimentalHdr10Enabled
                        ) {
                            InkChoiceChip(
                                label = "HDR10 · 实验",
                                selected = prefs.defaultColorDepth == StreamColorDepthPreference.BIT10_HDR10,
                                onClick = {
                                    val next = if (prefs.defaultColorDepth == StreamColorDepthPreference.BIT10_HDR10) {
                                        StreamColorDepthPreference.BIT8
                                    } else {
                                        StreamColorDepthPreference.BIT10_HDR10
                                    }
                                    coreBridge.setSessionColorDepth(next)
                                },
                            )
                        }
                    }
                }
            }
        }

        InkButton(
            text = "恢复默认画质",
            onClick = { coreBridge.resetStreamDefaults() },
            icon = LucideIcons.RotateCcw,
            style = InkButtonStyle.Ghost,
            modifier = Modifier.fillMaxWidth(),
            seed = 17,
        )
    }
}

@Composable
private fun QualitySectionLabel(
    icon: ImageVector,
    text: String,
) {
    val tokens = TelekinTheme.tokens
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        InkIcon(
            icon = icon,
            contentDescription = null,
            tint = tokens.accentPrimary,
            size = 16.dp,
        )
        Text(
            text = text,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.Bold,
            color = tokens.textPrimary,
        )
    }
}

@Composable
private fun QualityNotice(
    text: String,
    icon: ImageVector,
    onDismiss: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .inkSurface(
                fill = tokens.elevated,
                borderColor = tokens.textPrimary.copy(alpha = 0.85f),
                borderWidth = 1.8.dp,
                radius = 14.dp,
                seed = text.hashCode(),
                wobble = 0.7.dp,
            )
            .padding(start = 10.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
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
            color = tokens.textPrimary,
            modifier = Modifier.weight(1f),
        )
        InkActionText(text = "知道了", onClick = onDismiss)
    }
}

@Composable
private fun InkChoiceChip(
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
        label = "quality-chip-press",
    )
    val fill by animateColorAsState(
        targetValue = if (selected) tokens.accentPrimary else tokens.surface,
        animationSpec = tween(durationMillis = 150, easing = FastOutSlowInEasing),
        label = "quality-chip-fill",
    )
    val contentColor by animateColorAsState(
        targetValue = if (selected) tokens.accentForeground else tokens.textPrimary,
        animationSpec = tween(durationMillis = 150, easing = FastOutSlowInEasing),
        label = "quality-chip-content",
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
                borderWidth = if (selected) 2.3.dp else 1.8.dp,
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
            .padding(horizontal = 11.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
            color = contentColor,
            maxLines = 1,
            softWrap = false,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
private fun InkActionText(
    text: String,
    onClick: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Box(
        modifier = Modifier
            .clickable(onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 6.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = FontWeight.Bold,
            color = tokens.accentPrimary,
            maxLines = 1,
        )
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
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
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
