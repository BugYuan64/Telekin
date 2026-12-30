package com.bugyuan64.telekin.media

import java.util.Locale
import kotlin.math.pow
import kotlin.math.roundToInt

/** Quality tier / FPS / bitrate math aligned with shared presets. */
enum class QualityTier(
    val id: String,
    val label: String,
    val maxWidth: Int,
    val baseBitrateKbps: Int,
) {
    SMOOTH("smooth", "流畅", 1280, 2000),
    HD("hd", "高清", 1920, 4500),
    QHD("qhd", "超清", 2560, 9000),
    NATIVE("native", "原画", 0, 16000);

    companion object {
        fun fromPersisted(raw: String?): QualityTier = when (raw?.trim()?.lowercase(Locale.ROOT)) {
            "smooth" -> SMOOTH
            "hd" -> HD
            "qhd", "fhd" -> QHD
            "native" -> NATIVE
            else -> HD
        }

        fun fromMaxWidth(maxWidth: Int): QualityTier = when {
            maxWidth == 0 || maxWidth > 2560 -> NATIVE
            maxWidth <= 1280 -> SMOOTH
            maxWidth <= 1920 -> HD
            else -> QHD
        }
    }
}

enum class MobileNetworkKind { WIFI, CELLULAR, UNKNOWN }

/** Quality tier / FPS / bitrate math aligned with shared presets. */
object QualityMath {
    const val SCHEMA_VERSION = 2
    const val FPS_MIN = 15
    const val FPS_MAX = 60
    const val FPS_STEP = 15
    const val HIGH_FPS_MAX = 120
    const val BITRATE_MIN_KBPS = 300
    const val BITRATE_MAX_KBPS = 50_000
    const val BITRATE_ROUND_STEP_KBPS = 100
    const val REFERENCE_FPS = 30.0
    const val FPS_EXPONENT = 0.7
    const val MIN_FACTOR = 0.6
    const val MAX_FACTOR = 2.0

    fun fpsFactor(fps: Int): Double {
        val clamped = fps.coerceIn(5, 120).toDouble()
        return (clamped / REFERENCE_FPS).pow(FPS_EXPONENT).coerceIn(MIN_FACTOR, MAX_FACTOR)
    }

    fun effectiveBitrateKbps(
        tier: QualityTier,
        fps: Int,
        customBitrateKbps: Int? = null,
    ): Int {
        if (customBitrateKbps != null) {
            return customBitrateKbps.coerceIn(BITRATE_MIN_KBPS, BITRATE_MAX_KBPS)
        }
        val raw = tier.baseBitrateKbps * fpsFactor(fps)
        val rounded = (raw / BITRATE_ROUND_STEP_KBPS).roundToInt() * BITRATE_ROUND_STEP_KBPS
        return rounded.coerceIn(BITRATE_MIN_KBPS, BITRATE_MAX_KBPS)
    }

    fun defaultFpsForNetwork(networkKind: MobileNetworkKind): Int = when (networkKind) {
        MobileNetworkKind.WIFI -> 60
        MobileNetworkKind.CELLULAR, MobileNetworkKind.UNKNOWN -> 30
    }

    fun formatBitrateMbps(kbps: Int): String {
        val mbps = kbps.coerceAtLeast(0) / 1000.0
        return String.format(Locale.US, "%.1f Mbps", mbps)
    }

    /**
     * 判断主机是否处于「静止省电喂帧」：采集与编码帧率一致且明显低于用户目标帧率。
     * 该场景下主机只发送保活帧，并非编码或网络阻塞；反之采集正常而接收/编码掉帧才是链路问题。
     */
    fun isHostIdlePace(
        captureFps: Float?,
        encodeFps: Float?,
        targetFps: Int,
    ): Boolean {
        if (captureFps == null || encodeFps == null || targetFps <= 0) return false
        if (captureFps <= 0f) return false
        val captureMatchesEncode = kotlin.math.abs(captureFps - encodeFps) <= 3f
        return captureMatchesEncode && captureFps < targetFps * 0.75f
    }

    data class FpsDisplaySpec(val label: String, val denominator: Int)

    /**
     * 计算主界面「渲染/目标」卡片标签与分母：
     * - 主机静止省电时以主机实际保活帧率为分母，标签改为「渲染/省电」，避免误显示为掉帧故障；
     * - 正常或链路异常掉帧时仍以用户目标帧率为分母，暴露真实丢帧。
     */
    fun resolveFpsDisplay(
        captureFps: Float?,
        encodeFps: Float?,
        targetFps: Int,
    ): FpsDisplaySpec {
        return if (isHostIdlePace(captureFps, encodeFps, targetFps)) {
            val idleTarget = captureFps!!.toInt().coerceIn(1, targetFps)
            FpsDisplaySpec(label = "渲染/省电", denominator = idleTarget)
        } else {
            FpsDisplaySpec(label = "渲染/目标", denominator = targetFps)
        }
    }

    /**
     * 渲染帧率平滑：0 帧窗口同样参与 EMA 衰减，仅在结果极低（<0.5）时归零，
     * 避免静止保活或偶发空窗时帧率数字在 0 与当前帧率之间跳变。
     */
    fun smoothRenderedFps(prevSmoothed: Float, instantFps: Int): Float {
        val instant = instantFps.coerceAtLeast(0).toFloat()
        if (prevSmoothed <= 0f) {
            return instant
        }
        val next = prevSmoothed * 0.75f + instant * 0.25f
        return if (next < 0.5f) 0f else next
    }

    data class EffectiveStreamClampResult(
        val effectiveWidth: Int,
        val effectiveFps: Int,
        val effectiveBitrateKbps: Int,
        val widthClamped: Boolean,
        val fpsClamped: Boolean,
        val clampNotice: String?,
    )

    /**
     * Keep effective bitrate proportional to final FPS and clamp to decoder limits.
     */
    fun resolveEffectiveStreamClamp(
        tier: QualityTier,
        requestedFps: Int,
        customMaxWidth: Int?,
        customBitrateKbps: Int?,
        codecMime: String,
        summary: SupportedCodecsSummary?,
    ): EffectiveStreamClampResult {
        val targetWidth = (customMaxWidth ?: tier.maxWidth).coerceAtLeast(0)
        val decoderMaxWidth = summary?.maxWidthForMime(codecMime)?.coerceAtLeast(0) ?: 0

        val effectiveWidth: Int
        val widthClamped: Boolean
        if (targetWidth == 0) {
            if (decoderMaxWidth > 0) {
                effectiveWidth = decoderMaxWidth
                widthClamped = decoderMaxWidth < 3840
            } else {
                effectiveWidth = 0
                widthClamped = false
            }
        } else if (decoderMaxWidth > 0 && targetWidth > decoderMaxWidth) {
            effectiveWidth = decoderMaxWidth
            widthClamped = true
        } else {
            effectiveWidth = targetWidth
            widthClamped = false
        }

        val widthForCap = effectiveWidth.takeIf { it > 0 }
            ?: if (targetWidth == 0) 0 else targetWidth
        val fpsCap = summary?.maxFpsForWidth(codecMime, widthForCap) ?: 0
        val fpsClamped = fpsCap > 0 && requestedFps > fpsCap
        val effectiveFps = if (fpsClamped) fpsCap.coerceAtLeast(5) else requestedFps

        val notices = buildList {
            if (widthClamped) {
                val widthLabel = when (effectiveWidth) {
                    1280 -> "720p"
                    1920 -> "1080p"
                    2560 -> "2K"
                    3840 -> "4K"
                    else -> "${effectiveWidth}px"
                }
                add("本机解码分辨率上限为 $widthLabel，已限制")
            }
            if (fpsClamped) {
                val is4k = effectiveWidth >= 3840 || (targetWidth == 0 && decoderMaxWidth >= 3840)
                add(
                    if (is4k) {
                        "本机 4K 仅支持 ${effectiveFps}fps，已限制"
                    } else {
                        "本机解码仅支持 ${effectiveFps}fps，已限制"
                    },
                )
            }
        }
        return EffectiveStreamClampResult(
            effectiveWidth = effectiveWidth,
            effectiveFps = effectiveFps,
            effectiveBitrateKbps = effectiveBitrateKbps(tier, effectiveFps, customBitrateKbps),
            widthClamped = widthClamped,
            fpsClamped = fpsClamped,
            clampNotice = notices.takeIf { it.isNotEmpty() }?.joinToString("；")
        )
    }

    data class StreamPrefsV1Snapshot(
        val fps: Int,
        val bitrateKbps: Int,
        val maxWidth: Int,
        val schemaVersion: Int,
        val customized: Boolean?,
    )

    data class StreamPrefsV2MigrationResult(
        val tier: QualityTier,
        val fps: Int,
        val customBitrateKbps: Int?,
        val customMaxWidth: Int?,
        val allowHighFps: Boolean,
        val customized: Boolean,
        val migratedFromV1: Boolean,
        val notice: String?,
    )

    private const val MIGRATION_NOTICE =
        "画质默认已升级：1080p 高清（原 720p 流畅档已保留在画质抽屉）"

    fun migrateStreamPrefsV1ToV2(
        v1: StreamPrefsV1Snapshot,
        networkKind: MobileNetworkKind,
    ): StreamPrefsV2MigrationResult {
        if (v1.schemaVersion >= SCHEMA_VERSION) {
            val fps = v1.fps.coerceIn(FPS_MIN, HIGH_FPS_MAX)
            val tier = QualityTier.fromMaxWidth(v1.maxWidth)
            val autoBitrate = effectiveBitrateKbps(tier, fps, null)
            val customMaxWidth = v1.maxWidth.takeIf { it != tier.maxWidth }
            val customBitrate = v1.bitrateKbps.takeIf { it != autoBitrate }
            return StreamPrefsV2MigrationResult(
                tier = tier,
                fps = fps,
                customBitrateKbps = customBitrate,
                customMaxWidth = customMaxWidth,
                allowHighFps = fps > FPS_MAX,
                customized = v1.customized ?: (customBitrate != null || customMaxWidth != null),
                migratedFromV1 = false,
                notice = null,
            )
        }

        val isOldMobileDefault = v1.fps == 60 && v1.bitrateKbps == 3000 && v1.maxWidth == 1280
        val isOldDesktopDefault = v1.fps == 30 && v1.bitrateKbps == 4000 && v1.maxWidth == 1920
        if (v1.customized != true && (isOldMobileDefault || isOldDesktopDefault)) {
            return StreamPrefsV2MigrationResult(
                tier = QualityTier.HD,
                fps = defaultFpsForNetwork(networkKind),
                customBitrateKbps = null,
                customMaxWidth = null,
                allowHighFps = false,
                customized = false,
                migratedFromV1 = true,
                notice = MIGRATION_NOTICE,
            )
        }

        val fps = v1.fps.coerceIn(FPS_MIN, HIGH_FPS_MAX)
        val tier = QualityTier.fromMaxWidth(v1.maxWidth)
        val autoBitrate = effectiveBitrateKbps(tier, fps, null)
        return StreamPrefsV2MigrationResult(
            tier = tier,
            fps = fps,
            customBitrateKbps = v1.bitrateKbps.takeIf { it != autoBitrate },
            customMaxWidth = v1.maxWidth.takeIf { it != tier.maxWidth },
            allowHighFps = fps > FPS_MAX,
            customized = true,
            migratedFromV1 = true,
            notice = null,
        )
    }
}
