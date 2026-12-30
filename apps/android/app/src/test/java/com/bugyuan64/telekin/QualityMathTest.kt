package com.bugyuan64.telekin

import com.bugyuan64.telekin.media.LocalVideoCodecCap
import com.bugyuan64.telekin.media.MIME_VIDEO_AVC
import com.bugyuan64.telekin.media.MobileNetworkKind
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.media.QualityTier
import com.bugyuan64.telekin.media.SupportedCodecsSummary
import com.bugyuan64.telekin.media.summarizeSupportedCodecs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import com.bugyuan64.telekin.MiniJson.obj
import com.bugyuan64.telekin.MiniJson.number
import com.bugyuan64.telekin.MiniJson.array

private typealias JsonMap = Map<String, Any?>

private object MiniJson {
    fun parseObject(raw: String): JsonMap {
        val value = Parser(raw).parseValue()
        @Suppress("UNCHECKED_CAST")
        return value as JsonMap
    }

    @Suppress("UNCHECKED_CAST")
    fun Map<*, *>.obj(key: String): JsonMap = this[key] as JsonMap
    fun Map<*, *>.number(key: String): Double = (this[key] as Number).toDouble()
    fun Map<*, *>.array(key: String): List<*> = this[key] as List<*>

    private class Parser(private val raw: String) {
        private var i = 0
        fun parseValue(): Any? {
            skip()
            return when (raw[i]) {
                '{' -> parseObj()
                '[' -> parseArr()
                '"' -> parseStr()
                't' -> { i += 4; true }
                'f' -> { i += 5; false }
                'n' -> { i += 4; null }
                else -> parseNum()
            }
        }
        private fun parseObj(): JsonMap {
            i++; val map = LinkedHashMap<String, Any?>(); skip()
            if (raw[i] == '}') { i++; return map }
            while (true) {
                skip(); val key = parseStr(); skip(); i++
                map[key] = parseValue(); skip()
                if (raw[i] == '}') { i++; return map }
                i++
            }
        }
        private fun parseArr(): List<Any?> {
            i++; val list = ArrayList<Any?>(); skip()
            if (raw[i] == ']') { i++; return list }
            while (true) {
                list.add(parseValue()); skip()
                if (raw[i] == ']') { i++; return list }
                i++
            }
        }
        private fun parseStr(): String {
            i++; val sb = StringBuilder()
            while (raw[i] != '"') {
                if (raw[i] == '\\') {
                    i++
                    sb.append(when (raw[i]) { 'n' -> '\n'; 'r' -> '\r'; 't' -> '\t'; else -> raw[i] })
                } else sb.append(raw[i])
                i++
            }
            i++; return sb.toString()
        }
        private fun parseNum(): Double {
            val start = i
            while (i < raw.length && raw[i] !in ",}] \t\r\n") i++
            return raw.substring(start, i).toDouble()
        }
        private fun skip() { while (i < raw.length && raw[i].isWhitespace()) i++ }
    }
}

class QualityMathTest {
    private fun locatePresetFile(): File {
        var dir: File? = File(System.getProperty("user.dir") ?: ".").absoluteFile
        while (dir != null) {
            val candidate = File(dir, "crates/telekin-protocol/quality-presets.json")
            if (candidate.isFile) return candidate
            dir = dir.parentFile
        }
        error("quality-presets.json not found from ${System.getProperty("user.dir") ?: "."}")
    }

    @Test
    fun contractMatchesSharedQualityPresetsJson() {
        val file = locatePresetFile()
        val text = file.readText(Charsets.UTF_8)
        if (!text.trimStart().startsWith("{")) error("Bad JSON file=${file.absolutePath} text=$text")
        // org.json is only a compile-time stub in local Android unit tests; parse a tiny, self-contained JSON reader.
        val root = MiniJson.parseObject(text)
        assertEquals(QualityMath.SCHEMA_VERSION.toDouble(), root.number("schema_version"), 0.0)
        val fps = root.obj("fps")
        assertEquals(QualityMath.FPS_MIN.toDouble(), fps.number("min"), 0.0)
        assertEquals(QualityMath.FPS_MAX.toDouble(), fps.number("max"), 0.0)
        assertEquals(QualityMath.FPS_STEP.toDouble(), fps.number("step"), 0.0)
        assertEquals(QualityMath.HIGH_FPS_MAX.toDouble(), fps.number("high_fps_max"), 0.0)
        val bitrate = root.obj("bitrate")
        assertEquals(QualityMath.BITRATE_MIN_KBPS.toDouble(), bitrate.number("min_kbps"), 0.0)
        assertEquals(QualityMath.BITRATE_MAX_KBPS.toDouble(), bitrate.number("max_kbps"), 0.0)
        assertEquals(QualityMath.BITRATE_ROUND_STEP_KBPS.toDouble(), bitrate.number("round_step_kbps"), 0.0)
        assertEquals(QualityMath.REFERENCE_FPS, bitrate.number("reference_fps"), 1e-9)
        assertEquals(QualityMath.FPS_EXPONENT, bitrate.number("fps_exponent"), 1e-9)
        assertEquals(QualityMath.MIN_FACTOR, bitrate.number("min_factor"), 1e-9)
        assertEquals(QualityMath.MAX_FACTOR, bitrate.number("max_factor"), 1e-9)

        val jsonTiers = root.array("tiers")
        assertEquals(QualityTier.entries.size, jsonTiers.size)
        for (i in jsonTiers.indices) {
            val spec = jsonTiers[i] as Map<*, *>
            val tier = QualityTier.fromPersisted(spec["id"] as String)
            assertEquals(spec["id"], tier.id)
            // JSON labels are UTF-8 Chinese; the Kotlin source label is valid UTF-8 too.
            assertEquals((spec["label"] as String).trim(), tier.label)
            assertEquals((spec["max_width"] as Number).toInt(), tier.maxWidth)
            assertEquals((spec["base_bitrate_kbps"] as Number).toInt(), tier.baseBitrateKbps)
        }
        val defaults = root.obj("defaults")
        assertEquals("hd", defaults.obj("desktop")["tier"])
        assertEquals(60.0, defaults.obj("mobile_wifi").number("fps"), 0.0)
        assertEquals(30.0, defaults.obj("mobile_cellular").number("fps"), 0.0)
        assertEquals(30.0, defaults.obj("mobile_unknown").number("fps"), 0.0)
    }

    @Test
    fun effectiveBitrateMatrixMatchesProtocolReference() {
        val rows = listOf(
            QualityTier.SMOOTH to listOf(1200, 1700, 2000, 2700, 3200, 4000),
            QualityTier.HD to listOf(2800, 3800, 4500, 6000, 7300, 9000),
            QualityTier.QHD to listOf(5500, 7700, 9000, 12000, 14600, 18000),
            QualityTier.NATIVE to listOf(9800, 13700, 16000, 21300, 26000, 32000),
        )
        for ((tier, bitrates) in rows) {
            listOf(15, 24, 30, 45, 60, 120).zip(bitrates).forEach { (fps, kbps) ->
                assertEquals("$tier@$fps", kbps, QualityMath.effectiveBitrateKbps(tier, fps))
            }
        }
        assertEquals(6500, QualityMath.effectiveBitrateKbps(QualityTier.SMOOTH, 120, 6500))
        assertEquals(300, QualityMath.effectiveBitrateKbps(QualityTier.NATIVE, 15, 50))
        assertEquals(50000, QualityMath.effectiveBitrateKbps(QualityTier.NATIVE, 120, 99999))
    }

    @Test
    fun networkDefaultsAndFormatting() {
        assertEquals(60, QualityMath.defaultFpsForNetwork(MobileNetworkKind.WIFI))
        assertEquals(30, QualityMath.defaultFpsForNetwork(MobileNetworkKind.CELLULAR))
        assertEquals(30, QualityMath.defaultFpsForNetwork(MobileNetworkKind.UNKNOWN))
        assertEquals("7.3 Mbps", QualityMath.formatBitrateMbps(7300))
        assertEquals("4.5 Mbps", QualityMath.formatBitrateMbps(4500))
    }

    @Test
    fun codecSummaryResolutionFpsCapAnd4kClampEcho() {
        val cap = LocalVideoCodecCap(
            mimeType = MIME_VIDEO_AVC,
            decoderName = "hw.decoder",
            maxWidth = 3840,
            maxHeight = 2160,
            maxFps = 120,
            hardwareAccelerated = true,
            supportsLowLatency = true,
            supports10Bit = false,
            maxFps1080p = 60,
            maxFps2k = 60,
            maxFps4k = 30,
        )
        assertEquals(30, cap.maxFpsForWidth(0))
        assertEquals(30, cap.maxFpsForWidth(3840))
        assertEquals(60, cap.maxFpsForWidth(2560))
        assertEquals(60, cap.maxFpsForWidth(1920))
        val summary = summarizeSupportedCodecs(listOf(cap))
        assertEquals(3840, summary.maxWidthForMime(MIME_VIDEO_AVC))
        assertEquals(30, summary.maxFpsForWidth(MIME_VIDEO_AVC, 3840))

        val native60 = QualityMath.resolveEffectiveStreamClamp(
            tier = QualityTier.NATIVE,
            requestedFps = 60,
            customMaxWidth = null,
            customBitrateKbps = null,
            codecMime = MIME_VIDEO_AVC,
            summary = summary,
        )
        assertEquals(3840, native60.effectiveWidth)
        assertEquals(30, native60.effectiveFps)
        assertTrue(native60.fpsClamped)
        assertTrue(native60.clampNotice?.contains("30fps") == true)

        val hd60 = QualityMath.resolveEffectiveStreamClamp(
            tier = QualityTier.HD,
            requestedFps = 60,
            customMaxWidth = null,
            customBitrateKbps = null,
            codecMime = MIME_VIDEO_AVC,
            summary = summary,
        )
        assertEquals(1920, hd60.effectiveWidth)
        assertEquals(60, hd60.effectiveFps)
        assertFalse(hd60.fpsClamped)
        assertEquals(QualityMath.effectiveBitrateKbps(QualityTier.HD, 60), hd60.effectiveBitrateKbps)
    }

    @Test
    fun v1PreferencesMigrationScenarios() {
        val oldMobile = QualityMath.migrateStreamPrefsV1ToV2(
            QualityMath.StreamPrefsV1Snapshot(60, 3000, 1280, 1, null),
            MobileNetworkKind.WIFI,
        )
        assertTrue(oldMobile.migratedFromV1)
        assertFalse(oldMobile.customized)
        assertEquals(QualityTier.HD, oldMobile.tier)
        assertEquals(60, oldMobile.fps)
        assertEquals(null, oldMobile.customBitrateKbps)
        assertEquals(null, oldMobile.customMaxWidth)
        assertNotNull(oldMobile.notice)

        val oldDesktop = QualityMath.migrateStreamPrefsV1ToV2(
            QualityMath.StreamPrefsV1Snapshot(30, 4000, 1920, 1, null),
            MobileNetworkKind.CELLULAR,
        )
        assertTrue(oldDesktop.migratedFromV1)
        assertEquals(QualityTier.HD, oldDesktop.tier)
        assertEquals(30, oldDesktop.fps)
        assertEquals(null, oldDesktop.customBitrateKbps)

        val custom = QualityMath.migrateStreamPrefsV1ToV2(
            QualityMath.StreamPrefsV1Snapshot(90, 7777, 1600, 1, true),
            MobileNetworkKind.WIFI,
        )
        assertTrue(custom.migratedFromV1)
        assertTrue(custom.customized)
        assertEquals(90, custom.fps)
        assertTrue(custom.allowHighFps)
        assertEquals(QualityTier.HD, custom.tier)
        assertEquals(7777, custom.customBitrateKbps)
        assertEquals(1600, custom.customMaxWidth)

        val explicitCustomOldDefaults = QualityMath.migrateStreamPrefsV1ToV2(
            QualityMath.StreamPrefsV1Snapshot(60, 3000, 1280, 1, true),
            MobileNetworkKind.WIFI,
        )
        assertTrue(explicitCustomOldDefaults.migratedFromV1)
        assertTrue(explicitCustomOldDefaults.customized)
        assertEquals(QualityTier.SMOOTH, explicitCustomOldDefaults.tier)
        assertEquals(60, explicitCustomOldDefaults.fps)
        assertEquals(3000, explicitCustomOldDefaults.customBitrateKbps)
        assertEquals(null, explicitCustomOldDefaults.notice)

        val v2 = QualityMath.migrateStreamPrefsV1ToV2(
            QualityMath.StreamPrefsV1Snapshot(60, 7300, 1920, 2, false),
            MobileNetworkKind.WIFI,
        )
        assertFalse(v2.migratedFromV1)
        assertFalse(v2.customized)
        assertEquals(QualityTier.HD, v2.tier)
        assertEquals(60, v2.fps)
    }

    @Test
    fun fpsDisplayDistinguishesHostIdleKeepaliveFromLinkDrop() {
        // 截图场景：主机只发 7/15 帧保活，编码与采集一致 -> 显示省电分母，不误报为相对 30 掉帧。
        val oldKeepalive = QualityMath.resolveFpsDisplay(7f, 7f, 30)
        assertEquals("渲染/省电", oldKeepalive.label)
        assertEquals(7, oldKeepalive.denominator)

        val newKeepalive = QualityMath.resolveFpsDisplay(15f, 15f, 30)
        assertEquals("渲染/省电", newKeepalive.label)
        assertEquals(15, newKeepalive.denominator)

        // 链路异常掉帧：主机采集满 30，但编码/输出掉到 12 -> 仍以目标 30 为分母暴露丢帧。
        val linkDrop = QualityMath.resolveFpsDisplay(30f, 12f, 30)
        assertEquals("渲染/目标", linkDrop.label)
        assertEquals(30, linkDrop.denominator)

        // 正常满帧率或未拿到遥测：显示目标 30。
        assertEquals("渲染/目标", QualityMath.resolveFpsDisplay(29f, 29f, 30).label)
        assertEquals("渲染/目标", QualityMath.resolveFpsDisplay(null, null, 30).label)
        assertEquals("渲染/目标", QualityMath.resolveFpsDisplay(0f, 0f, 30).label)
    }

    @Test
    fun smoothRenderedFpsDecaysZeroWindowsInsteadOfImmediateZeroReset() {
        val first = QualityMath.smoothRenderedFps(0f, 15)
        assertEquals(15f, first)
        // 单个 0 帧窗口不会从 15 直接跳到 0。
        val afterOneZero = QualityMath.smoothRenderedFps(first, 0)
        assertEquals(11.25f, afterOneZero, 0.001f)
        // 连续空窗最终平滑收敛到 0。
        var value = afterOneZero
        repeat(20) { value = QualityMath.smoothRenderedFps(value, 0) }
        assertEquals(0f, value)
    }
}
