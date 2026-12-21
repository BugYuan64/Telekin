package com.bugyuan64.telekin.media

import java.util.Locale

/**
 * Preferred video codec for Telekin remote desktop streaming.
 */
enum class StreamCodecPreference(
    val persistedValue: String,
    val displayLabel: String,
) {
    H264("h264", "H.264"),
    H265("h265", "H.265 (HEVC)"),
    AV1("av1", "AV1");

    companion object {
        fun fromPersisted(raw: String?): StreamCodecPreference {
            return when (raw?.trim()?.lowercase(Locale.ROOT)) {
                "h264", "avc", "video/avc" -> H264
                "h265", "hevc", "video/hevc" -> H265
                "av1", "av01", "video/av01" -> AV1
                else -> H264
            }
        }
    }
}

/**
 * Preferred chroma subsampling mode (standard 4:2:0 vs. true-color 4:4:4).
 */
enum class StreamChromaPreference(
    val persistedValue: String,
    val displayLabel: String,
) {
    YUV420("yuv420", "4:2:0 标准"),
    YUV444("yuv444", "4:4:4 真彩");

    companion object {
        fun fromPersisted(raw: String?): StreamChromaPreference {
            return when (raw?.trim()?.lowercase(Locale.ROOT)) {
                "yuv444", "444", "4:4:4" -> YUV444
                "yuv420", "420", "4:2:0" -> YUV420
                else -> YUV420
            }
        }
    }
}

/**
 * Preferred color depth / dynamic range mode (8-bit SDR vs. 10-bit HDR10).
 */
enum class StreamColorDepthPreference(
    val persistedValue: String,
    val displayLabel: String,
) {
    BIT8("bit8", "8-bit SDR"),
    BIT10_HDR10("bit10_hdr10", "10-bit HDR10");

    companion object {
        fun fromPersisted(raw: String?): StreamColorDepthPreference {
            return when (raw?.trim()?.lowercase(Locale.ROOT)) {
                "bit10_hdr10", "hdr10", "10bit", "bit10" -> BIT10_HDR10
                "bit8", "sdr", "8bit" -> BIT8
                else -> BIT8
            }
        }
    }
}

/**
 * Current quality configuration evaluated for codec / 4:4:4 / HDR10 compatibility.
 */
data class QualityProfileInput(
    val codec: StreamCodecPreference,
    val chroma: StreamChromaPreference,
    val colorDepth: StreamColorDepthPreference,
    val bitrateKbps: Int,
    val maxWidth: Int,
    val fps: Int,
)

enum class QualityIssueId {
    HDR_NEEDS_HEVC_OR_AV1,
    TRUE_COLOR_HDR_COMBO,
    TRUE_COLOR_LOW_BITRATE,
    TRUE_COLOR_LOW_RESOLUTION,
    DEVICE_CODEC_UNSUPPORTED,
    DEVICE_10BIT_UNSUPPORTED,
    DISPLAY_HDR10_UNSUPPORTED,
    DEVICE_YUV444_UNSUPPORTED,
}

enum class QualityIssueSeverity {
    WARN,
    INFO,
}

/**
 * Partial override recommended to resolve a [QualityCompatibilityIssue].
 */
data class QualityPatch(
    val codec: StreamCodecPreference? = null,
    val chroma: StreamChromaPreference? = null,
    val colorDepth: StreamColorDepthPreference? = null,
    val bitrateKbps: Int? = null,
    val maxWidth: Int? = null,
    val fps: Int? = null,
)

data class QualityCompatibilityIssue(
    val id: QualityIssueId,
    val severity: QualityIssueSeverity,
    val message: String,
    val recommendedPatch: QualityPatch? = null,
)

/**
 * Platform-independent summary of local device decoder & display capabilities for pure-Kotlin validation.
 */
data class DeviceCodecSupportSummary(
    val h264: Boolean = true,
    val h265: Boolean = false,
    val av1: Boolean = false,
    val h265TenBit: Boolean = false,
    val av1TenBit: Boolean = false,
    val displayHdr10: Boolean = true,
    val yuv444: Boolean = true,
)

/**
 * Result of enforcing hard local capability limits before sending a stream request to the host.
 */
data class EnforcedQualityResult(
    val effective: QualityProfileInput,
    val downgraded: Boolean,
    val reasons: List<String>,
)

/**
 * Pure-Kotlin quality, codec, 4:4:4 true-color, and HDR10 compatibility validator and patch applier.
 *
 * Shared quality semantics for the Android client, aligned with telekin-protocol quality presets and
 * local decoder capability checks (`DEVICE_CODEC_UNSUPPORTED`, `DEVICE_10BIT_UNSUPPORTED`).
 */
object QualitySemantics {

    const val TRUE_COLOR_MIN_RECOMMENDED_BITRATE_KBPS = 8000
    const val TRUE_COLOR_RECOMMENDED_BITRATE_KBPS = 12000
    const val TRUE_COLOR_MIN_RECOMMENDED_WIDTH = 1920

    /**
     * Validates codec, 4:4:4 chroma, 10-bit HDR10, bitrate, resolution, and optional local device
     * decoder support, returning warnings/hints with actionable [QualityPatch] recommendations.
     */
    fun validateCompatibility(
        input: QualityProfileInput,
        deviceSupport: DeviceCodecSupportSummary? = null,
    ): List<QualityCompatibilityIssue> {
        val issues = mutableListOf<QualityCompatibilityIssue>()

        if (input.colorDepth == StreamColorDepthPreference.BIT10_HDR10 &&
            input.codec == StreamCodecPreference.H264
        ) {
            val recommendedCodec = pickHdrCodec(deviceSupport)
            val patch = if (recommendedCodec != null) {
                QualityPatch(codec = recommendedCodec)
            } else {
                QualityPatch(colorDepth = StreamColorDepthPreference.BIT8)
            }
            issues += QualityCompatibilityIssue(
                id = QualityIssueId.HDR_NEEDS_HEVC_OR_AV1,
                severity = QualityIssueSeverity.WARN,
                message = "HDR10 10-bit 需要 H.265 或 AV1 编码器，当前 H.264 无法承载标准 HDR10。",
                recommendedPatch = patch,
            )
        }

        if (input.chroma == StreamChromaPreference.YUV444 &&
            input.colorDepth == StreamColorDepthPreference.BIT10_HDR10
        ) {
            issues += QualityCompatibilityIssue(
                id = QualityIssueId.TRUE_COLOR_HDR_COMBO,
                severity = QualityIssueSeverity.WARN,
                message = "真彩 4:4:4 与 HDR10 10-bit 同时开启时，多数显卡与移动端解码器不支持硬件解码，建议二选一。",
                recommendedPatch = QualityPatch(colorDepth = StreamColorDepthPreference.BIT8),
            )
        }

        if (input.chroma == StreamChromaPreference.YUV444 &&
            input.bitrateKbps < TRUE_COLOR_MIN_RECOMMENDED_BITRATE_KBPS
        ) {
            issues += QualityCompatibilityIssue(
                id = QualityIssueId.TRUE_COLOR_LOW_BITRATE,
                severity = QualityIssueSeverity.INFO,
                message = "真彩 4:4:4 模式建议目标码率不低于 8000 kbps，当前码率偏低可能反而损失文字锐度。",
                recommendedPatch = QualityPatch(bitrateKbps = TRUE_COLOR_RECOMMENDED_BITRATE_KBPS),
            )
        }

        if (input.chroma == StreamChromaPreference.YUV444 &&
            input.maxWidth > 0 &&
            input.maxWidth < TRUE_COLOR_MIN_RECOMMENDED_WIDTH
        ) {
            issues += QualityCompatibilityIssue(
                id = QualityIssueId.TRUE_COLOR_LOW_RESOLUTION,
                severity = QualityIssueSeverity.INFO,
                message = "真彩 4:4:4 在 720p 缩放档下收益有限，建议将分辨率上限设为 1080p 或原始分辨率。",
                recommendedPatch = QualityPatch(maxWidth = TRUE_COLOR_MIN_RECOMMENDED_WIDTH),
            )
        }

        if (deviceSupport != null) {
            val codecSupported = when (input.codec) {
                StreamCodecPreference.H264 -> deviceSupport.h264
                StreamCodecPreference.H265 -> deviceSupport.h265
                StreamCodecPreference.AV1 -> deviceSupport.av1
            }

            if (!codecSupported) {
                val fallback = pickFallbackCodec(input, deviceSupport)
                issues += QualityCompatibilityIssue(
                    id = QualityIssueId.DEVICE_CODEC_UNSUPPORTED,
                    severity = QualityIssueSeverity.WARN,
                    message = "当前设备未检测到 ${input.codec.displayLabel} 解码支持，建议回退至 ${fallback.displayLabel}。",
                    recommendedPatch = QualityPatch(codec = fallback),
                )
            }

            if (input.colorDepth == StreamColorDepthPreference.BIT10_HDR10) {
                val effectiveTenBitSupported = when (input.codec) {
                    StreamCodecPreference.H264 ->
                        (deviceSupport.h265 && deviceSupport.h265TenBit) ||
                            (deviceSupport.av1 && deviceSupport.av1TenBit)

                    StreamCodecPreference.H265 -> if (deviceSupport.h265) {
                        deviceSupport.h265TenBit
                    } else {
                        deviceSupport.av1 && deviceSupport.av1TenBit
                    }

                    StreamCodecPreference.AV1 -> if (deviceSupport.av1) {
                        deviceSupport.av1TenBit
                    } else {
                        deviceSupport.h265 && deviceSupport.h265TenBit
                    }
                }

                if (!effectiveTenBitSupported) {
                    issues += QualityCompatibilityIssue(
                        id = QualityIssueId.DEVICE_10BIT_UNSUPPORTED,
                        severity = QualityIssueSeverity.WARN,
                        message = "当前设备解码器不支持 ${input.codec.displayLabel} 10-bit HDR10，建议回退为 8-bit SDR。",
                        recommendedPatch = QualityPatch(colorDepth = StreamColorDepthPreference.BIT8),
                    )
                } else if (!deviceSupport.displayHdr10) {
                    issues += QualityCompatibilityIssue(
                        id = QualityIssueId.DISPLAY_HDR10_UNSUPPORTED,
                        severity = QualityIssueSeverity.WARN,
                        message = "当前设备屏幕未声明支持 HDR10 输出，已建议回退为 8-bit SDR 以避免偏色。",
                        recommendedPatch = QualityPatch(colorDepth = StreamColorDepthPreference.BIT8),
                    )
                }
            }

            if (input.chroma == StreamChromaPreference.YUV444 && !deviceSupport.yuv444) {
                issues += QualityCompatibilityIssue(
                    id = QualityIssueId.DEVICE_YUV444_UNSUPPORTED,
                    severity = QualityIssueSeverity.WARN,
                    message = "当前设备硬解未声明支持 4:4:4 色度采样，建议回退至 4:2:0 标准。",
                    recommendedPatch = QualityPatch(chroma = StreamChromaPreference.YUV420),
                )
            }
        }

        return issues
    }

    /**
     * Merges all recommended patches from [issues] onto [input], producing a one-tap valid profile.
     *
     * When [QualityIssueId.TRUE_COLOR_HDR_COMBO], [QualityIssueId.DEVICE_10BIT_UNSUPPORTED], or
     * [QualityIssueId.DISPLAY_HDR10_UNSUPPORTED] is present alongside
     * [QualityIssueId.HDR_NEEDS_HEVC_OR_AV1], SDR 8-bit fallback takes precedence without forcibly
     * switching the codec away from H.264.
     */
    fun applyRecommendedPatch(
        input: QualityProfileInput,
        issues: List<QualityCompatibilityIssue>,
    ): QualityProfileInput {
        val dropHdrToSdr = issues.any {
            it.id == QualityIssueId.TRUE_COLOR_HDR_COMBO ||
                it.id == QualityIssueId.DEVICE_10BIT_UNSUPPORTED ||
                it.id == QualityIssueId.DISPLAY_HDR10_UNSUPPORTED
        }

        var next = input
        for (issue in issues) {
            val patch = issue.recommendedPatch ?: continue
            if (dropHdrToSdr && issue.id == QualityIssueId.HDR_NEEDS_HEVC_OR_AV1) {
                continue
            }
            next = next.copy(
                codec = patch.codec ?: next.codec,
                chroma = patch.chroma ?: next.chroma,
                colorDepth = patch.colorDepth ?: next.colorDepth,
                bitrateKbps = patch.bitrateKbps ?: next.bitrateKbps,
                maxWidth = patch.maxWidth ?: next.maxWidth,
                fps = patch.fps ?: next.fps,
            )
        }
        return next
    }

    /**
     * Enforces hard local device / protocol compatibility constraints before requesting a stream,
     * deterministically downgrading unsupported HDR10, 4:4:4, or codec selections while leaving
     * soft informational hints (low bitrate / resolution) intact.
     */
    fun enforceSupportedOptions(
        input: QualityProfileInput,
        deviceSupport: DeviceCodecSupportSummary?,
    ): EnforcedQualityResult {
        val allIssues = validateCompatibility(input, deviceSupport)
        val hardIssues = allIssues.filter { it.severity == QualityIssueSeverity.WARN }
        if (hardIssues.isEmpty()) {
            return EnforcedQualityResult(
                effective = input,
                downgraded = false,
                reasons = emptyList(),
            )
        }
        val firstPass = applyRecommendedPatch(input, hardIssues)
        // Re-validate once in case switching codec exposed a secondary hard constraint.
        val secondHard = validateCompatibility(firstPass, deviceSupport)
            .filter { it.severity == QualityIssueSeverity.WARN }
        val finalProfile = if (secondHard.isEmpty()) {
            firstPass
        } else {
            applyRecommendedPatch(firstPass, secondHard)
        }
        val reasons = (hardIssues + secondHard).map { it.message }.distinct()
        return EnforcedQualityResult(
            effective = finalProfile,
            downgraded = finalProfile != input,
            reasons = reasons,
        )
    }

    /**
     * Deterministic runtime downgrade ladder invoked when Android `MediaCodec.configure` or
     * `MediaCodec.start` rejects an advanced stream configuration on a physical device.
     *
     * Returns the next safer configuration, or `null` if already at baseline H.264 8-bit 4:2:0.
     */
    fun computeRuntimeDecoderFallback(current: QualityProfileInput): QualityProfileInput? {
        return when {
            current.colorDepth == StreamColorDepthPreference.BIT10_HDR10 -> current.copy(
                colorDepth = StreamColorDepthPreference.BIT8,
                chroma = StreamChromaPreference.YUV420,
            )

            current.chroma == StreamChromaPreference.YUV444 -> current.copy(
                chroma = StreamChromaPreference.YUV420,
            )

            current.codec != StreamCodecPreference.H264 -> current.copy(
                codec = StreamCodecPreference.H264,
                chroma = StreamChromaPreference.YUV420,
                colorDepth = StreamColorDepthPreference.BIT8,
            )

            else -> null
        }
    }

    private fun pickHdrCodec(deviceSupport: DeviceCodecSupportSummary?): StreamCodecPreference? {
        if (deviceSupport == null) return StreamCodecPreference.H265
        if (!deviceSupport.displayHdr10) return null
        if (deviceSupport.h265 && deviceSupport.h265TenBit) return StreamCodecPreference.H265
        if (deviceSupport.av1 && deviceSupport.av1TenBit) return StreamCodecPreference.AV1
        if (deviceSupport.h265) return StreamCodecPreference.H265
        if (deviceSupport.av1) return StreamCodecPreference.AV1
        return null
    }

    private fun pickFallbackCodec(
        input: QualityProfileInput,
        deviceSupport: DeviceCodecSupportSummary,
    ): StreamCodecPreference {
        val wantsHdr = input.colorDepth == StreamColorDepthPreference.BIT10_HDR10 &&
            deviceSupport.displayHdr10
        return when (input.codec) {
            StreamCodecPreference.H265 -> when {
                wantsHdr && deviceSupport.av1 && deviceSupport.av1TenBit -> StreamCodecPreference.AV1
                deviceSupport.h264 -> StreamCodecPreference.H264
                deviceSupport.av1 -> StreamCodecPreference.AV1
                else -> StreamCodecPreference.H264
            }

            StreamCodecPreference.AV1 -> when {
                wantsHdr && deviceSupport.h265 && deviceSupport.h265TenBit -> StreamCodecPreference.H265
                deviceSupport.h264 -> StreamCodecPreference.H264
                deviceSupport.h265 -> StreamCodecPreference.H265
                else -> StreamCodecPreference.H264
            }

            StreamCodecPreference.H264 -> when {
                deviceSupport.h265 -> StreamCodecPreference.H265
                deviceSupport.av1 -> StreamCodecPreference.AV1
                else -> StreamCodecPreference.H264
            }
        }
    }
}
