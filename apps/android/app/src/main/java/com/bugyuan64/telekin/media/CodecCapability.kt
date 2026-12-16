package com.bugyuan64.telekin.media

import android.content.Context
import android.hardware.display.DisplayManager
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.os.Build
import android.view.Display
import java.util.Locale

/**
 * Hardware/software video decoder capability probed via Android [MediaCodecList].
 */
data class LocalVideoCodecCap(
    val mimeType: String,
    val decoderName: String,
    val maxWidth: Int,
    val maxHeight: Int,
    val maxFps: Int,
    val hardwareAccelerated: Boolean,
    val supportsLowLatency: Boolean,
    val supports10Bit: Boolean,
    val supportsYuv444: Boolean = false,
    val maxFps1080p: Int = 0,
    val maxFps2k: Int = 0,
    val maxFps4k: Int = 0,
) {
    /** Resolution-aware FPS ceiling. Unknown/0 probes fall back to the decoder-wide [maxFps]. */
    fun maxFpsForWidth(targetWidth: Int): Int {
        val bucket = when {
            targetWidth == 0 || targetWidth >= 3840 -> maxFps4k
            targetWidth >= 2560 -> maxFps2k
            targetWidth >= 1920 -> maxFps1080p
            else -> 0
        }
        return when {
            bucket > 0 && maxFps > 0 -> minOf(bucket, maxFps)
            bucket > 0 -> bucket
            else -> maxFps
        }
    }
}

/**
 * Aggregated decoder capabilities derived from [LocalVideoCodecCap] entries,
 * providing consistent codec, hardware, 10-bit/HDR10, and 4:4:4 queries across UI and CoreBridge.
 */
data class SupportedCodecsSummary(
    val caps: List<LocalVideoCodecCap>,
    val supportsAvc: Boolean,
    val supportsHevc: Boolean,
    val supportsAv1: Boolean,
    val hasHardwareAvc: Boolean,
    val hasHardwareHevc: Boolean,
    val hasHardwareAv1: Boolean,
    val supports10Bit: Boolean,
    val supportsYuv444: Boolean,
    val supportsLowLatency: Boolean,
    val displaySupportsHdr10: Boolean = false,
    val displayLabel: String,
) {
    fun bestForMime(mimeType: String): LocalVideoCodecCap? =
        caps.firstOrNull { it.mimeType.equals(mimeType, ignoreCase = true) }

    fun supportsMime(mimeType: String): Boolean = bestForMime(mimeType) != null

    fun supports10BitForMime(mimeType: String): Boolean =
        caps.any { it.mimeType.equals(mimeType, ignoreCase = true) && it.supports10Bit }

    fun supportsYuv444ForMime(mimeType: String): Boolean =
        caps.any { it.mimeType.equals(mimeType, ignoreCase = true) && it.supportsYuv444 }

    /** FPS ceiling for the requested MIME at a target width; zero means unknown/unconstrained. */
    fun maxFpsForWidth(mimeType: String, targetWidth: Int): Int {
        val matching = caps.filter { it.mimeType.equals(mimeType, ignoreCase = true) }
        if (matching.isEmpty()) return 0
        // Prefer hardware decoders, matching the ordering used by summarizeSupportedCodecs.
        val preferred = matching.firstOrNull { it.hardwareAccelerated } ?: matching.first()
        return preferred.maxFpsForWidth(targetWidth)
    }

    /** Best decoder width ceiling for a MIME; zero means unknown/unconstrained. */
    fun maxWidthForMime(mimeType: String): Int =
        caps.filter { it.mimeType.equals(mimeType, ignoreCase = true) }
            .maxOfOrNull { it.maxWidth.coerceAtLeast(0) } ?: 0
}

const val MIME_VIDEO_AVC = "video/avc"
const val MIME_VIDEO_HEVC = "video/hevc"
const val MIME_VIDEO_AV1 = "video/av01"

private val TARGET_VIDEO_MIMES = listOf(
    MIME_VIDEO_AVC,
    MIME_VIDEO_HEVC,
    MIME_VIDEO_AV1,
)

private val CODEC_CAP_COMPARATOR = compareByDescending<LocalVideoCodecCap> { it.hardwareAccelerated }
    .thenByDescending { it.supportsLowLatency }
    .thenByDescending { it.maxWidth.toLong() * it.maxHeight.toLong() }
    .thenByDescending { it.maxFps }
    .thenBy { it.decoderName }

/**
 * Summarizes a probed list of [LocalVideoCodecCap] entries into a consistent capability snapshot
 * usable by both Compose UI (settings/session drawers) and CoreBridge codec negotiation.
 */
fun summarizeSupportedCodecs(
    caps: List<LocalVideoCodecCap>,
    displaySupportsHdr10: Boolean = false,
): SupportedCodecsSummary {
    val grouped = caps.groupBy { it.mimeType.lowercase(Locale.ROOT) }
        .mapValues { (_, list) -> list.sortedWith(CODEC_CAP_COMPARATOR) }

    val orderedMimes = buildList {
        for (mime in TARGET_VIDEO_MIMES) {
            if (grouped.containsKey(mime)) add(mime)
        }
        for (mime in grouped.keys) {
            if (mime !in this) add(mime)
        }
    }

    val normalizedCaps = orderedMimes.flatMap { grouped[it].orEmpty() }

    val avcList = grouped[MIME_VIDEO_AVC].orEmpty()
    val hevcList = grouped[MIME_VIDEO_HEVC].orEmpty()
    val av1List = grouped[MIME_VIDEO_AV1].orEmpty()

    val displayLabel = if (orderedMimes.isEmpty()) {
        "未检测到解码器"
    } else {
        orderedMimes.joinToString(" · ") { mime ->
            val list = grouped[mime].orEmpty()
            val best = list.first()
            val shortMime = when (mime) {
                MIME_VIDEO_AVC -> "H.264"
                MIME_VIDEO_HEVC -> "HEVC"
                MIME_VIDEO_AV1 -> "AV1"
                else -> best.mimeType
            }
            val tags = mutableListOf(if (best.hardwareAccelerated) "HW" else "SW")
            if (list.any { it.supports10Bit }) {
                tags.add("10bit")
            }
            if (list.any { it.supportsYuv444 }) {
                tags.add("4:4:4")
            }
            "$shortMime(${tags.joinToString("/")})"
        }
    }

    return SupportedCodecsSummary(
        caps = normalizedCaps,
        supportsAvc = avcList.isNotEmpty(),
        supportsHevc = hevcList.isNotEmpty(),
        supportsAv1 = av1List.isNotEmpty(),
        hasHardwareAvc = avcList.any { it.hardwareAccelerated },
        hasHardwareHevc = hevcList.any { it.hardwareAccelerated },
        hasHardwareAv1 = av1List.any { it.hardwareAccelerated },
        supports10Bit = normalizedCaps.any { it.supports10Bit },
        supportsYuv444 = normalizedCaps.any { it.supportsYuv444 },
        supportsLowLatency = normalizedCaps.any { it.supportsLowLatency },
        displaySupportsHdr10 = displaySupportsHdr10,
        displayLabel = displayLabel,
    )
}

/**
 * Probes whether the device's primary display natively advertises HDR10 output support.
 *
 * Prevents advertising end-to-end HDR10 capability on devices whose SoC has a 10-bit decoder
 * profile but whose panel/display pipeline is SDR-only.
 */
@Suppress("DEPRECATION")
fun probeDisplaySupportsHdr10(context: Context): Boolean {
    return try {
        val dm = context.getSystemService(DisplayManager::class.java)
        val display = dm?.getDisplay(Display.DEFAULT_DISPLAY) ?: return false
        val types = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            display.mode?.supportedHdrTypes
        } else {
            display.hdrCapabilities?.supportedHdrTypes
        } ?: return false
        types.any { it == Display.HdrCapabilities.HDR_TYPE_HDR10 }
    } catch (_: Throwable) {
        false
    }
}

/**
 * Enumerates regular Android video decoders for H.264 (`video/avc`), HEVC (`video/hevc`),
 * and AV1 (`video/av01`), reading resolution/FPS ceilings, low-latency support (API 30+),
 * hardware acceleration (API 29+), 10-bit profiles, and YUV 4:4:4 profiles where exposed.
 *
 * Hardware-accelerated decoders are always preferred and sorted ahead of software fallbacks.
 * If [includeSoftwareFallback] is true and a MIME type has no hardware decoder (for example
 * on an Android emulator or an older SoC without AV1 hardware), the best software decoder
 * for that MIME is retained.
 */
fun probeHardwareVideoDecoders(includeSoftwareFallback: Boolean = true): List<LocalVideoCodecCap> {
    val codecInfos = try {
        MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
    } catch (_: Throwable) {
        return emptyList()
    }

    val allMatched = mutableListOf<LocalVideoCodecCap>()

    for (info in codecInfos) {
        if (info.isEncoder) continue
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && info.isAlias) continue

        val supportedTypes = info.supportedTypes
        for (mime in TARGET_VIDEO_MIMES) {
            if (!supportedTypes.any { it.equals(mime, ignoreCase = true) }) continue

            val caps = try {
                info.getCapabilitiesForType(mime)
            } catch (_: Throwable) {
                continue
            }
            val videoCaps = caps.videoCapabilities ?: continue

            val hardware = isHardwareDecoder(info)
            val lowLatency = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                caps.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
            } else {
                false
            }
            val supports10Bit = has10BitProfile(mime, caps.profileLevels)
            val supportsYuv444 = hasYuv444Profile(mime, caps.profileLevels)

            allMatched.add(
                LocalVideoCodecCap(
                    mimeType = mime,
                    decoderName = info.name,
                    maxWidth = videoCaps.supportedWidths.upper,
                    maxHeight = videoCaps.supportedHeights.upper,
                    maxFps = videoCaps.supportedFrameRates.upper,
                    hardwareAccelerated = hardware,
                    supportsLowLatency = lowLatency,
                    supports10Bit = supports10Bit,
                    supportsYuv444 = supportsYuv444,
                    maxFps1080p = probeMaxFps(videoCaps, 1920, 1080),
                    maxFps2k = probeMaxFps(videoCaps, 2560, 1440),
                    maxFps4k = probeMaxFps(videoCaps, 3840, 2160),
                ),
            )
        }
    }

    val result = mutableListOf<LocalVideoCodecCap>()
    for (mime in TARGET_VIDEO_MIMES) {
        val perMime = allMatched.filter { it.mimeType == mime }.sortedWith(CODEC_CAP_COMPARATOR)
        val hw = perMime.filter { it.hardwareAccelerated }
        if (hw.isNotEmpty()) {
            result.addAll(hw)
        } else if (includeSoftwareFallback && perMime.isNotEmpty()) {
            result.add(perMime.first())
        }
    }
    return result
}

private fun probeMaxFps(
    videoCaps: MediaCodecInfo.VideoCapabilities,
    width: Int,
    height: Int,
): Int = runCatching {
    if (!videoCaps.isSizeSupported(width, height)) return@runCatching 0
    videoCaps.getSupportedFrameRatesFor(width, height)?.upper?.toInt()?.coerceAtLeast(0) ?: 0
}.getOrDefault(0)

private fun isHardwareDecoder(info: MediaCodecInfo): Boolean {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        return info.isHardwareAccelerated
    }
    val lower = info.name.lowercase(Locale.ROOT)
    return !lower.startsWith("omx.google.") &&
        !lower.startsWith("c2.android.") &&
        !lower.startsWith("omx.ffmpeg.") &&
        !lower.contains(".sw.") &&
        !lower.contains("software")
}

private fun has10BitProfile(
    mime: String,
    profileLevels: Array<MediaCodecInfo.CodecProfileLevel>?,
): Boolean {
    if (profileLevels.isNullOrEmpty()) return false
    return when (mime) {
        MIME_VIDEO_HEVC -> profileLevels.any { pl ->
            pl.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10 ||
                pl.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10 ||
                (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
                    pl.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10Plus)
        }

        MIME_VIDEO_AV1 -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            profileLevels.any { pl ->
                pl.profile == MediaCodecInfo.CodecProfileLevel.AV1ProfileMain10 ||
                    pl.profile == MediaCodecInfo.CodecProfileLevel.AV1ProfileMain10HDR10 ||
                    pl.profile == MediaCodecInfo.CodecProfileLevel.AV1ProfileMain10HDR10Plus
            }
        } else {
            false
        }

        MIME_VIDEO_AVC -> profileLevels.any { pl ->
            pl.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileHigh10
        }

        else -> false
    }
}

private fun hasYuv444Profile(
    mime: String,
    profileLevels: Array<MediaCodecInfo.CodecProfileLevel>?,
): Boolean {
    if (profileLevels.isNullOrEmpty()) return false
    return when (mime) {
        MIME_VIDEO_AVC -> profileLevels.any { pl ->
            pl.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileHigh444
        }

        // Android's public MediaCodecInfo.CodecProfileLevel does not define HEVC Range Extensions
        // (RExt) or AV1 High 4:4:4 profile constants; default safely to false to avoid advertising
        // unverified 4:4:4 decoder support.
        MIME_VIDEO_HEVC,
        MIME_VIDEO_AV1,
        -> false

        else -> false
    }
}
