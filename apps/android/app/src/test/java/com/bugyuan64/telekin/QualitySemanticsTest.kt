package com.bugyuan64.telekin

import com.bugyuan64.telekin.core.SignalingServerSwitchPolicy
import com.bugyuan64.telekin.media.DeviceCodecSupportSummary
import com.bugyuan64.telekin.media.QualityIssueId
import com.bugyuan64.telekin.media.QualityIssueSeverity
import com.bugyuan64.telekin.media.QualityProfileInput
import com.bugyuan64.telekin.media.QualitySemantics
import com.bugyuan64.telekin.media.StreamChromaPreference
import com.bugyuan64.telekin.media.StreamCodecPreference
import com.bugyuan64.telekin.media.StreamColorDepthPreference
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class QualitySemanticsTest {

    @Test
    fun hdr10WithH264WarnsAndRecommendsHevcUpgrade() {
        val input = QualityProfileInput(
            codec = StreamCodecPreference.H264,
            chroma = StreamChromaPreference.YUV420,
            colorDepth = StreamColorDepthPreference.BIT10_HDR10,
            bitrateKbps = 10_000,
            maxWidth = 1920,
            fps = 60,
        )

        val issues = QualitySemantics.validateCompatibility(input)
        assertEquals(1, issues.size)
        assertEquals(QualityIssueId.HDR_NEEDS_HEVC_OR_AV1, issues[0].id)
        assertEquals(QualityIssueSeverity.WARN, issues[0].severity)

        val patched = QualitySemantics.applyRecommendedPatch(input, issues)
        assertEquals(StreamCodecPreference.H265, patched.codec)
        assertEquals(StreamColorDepthPreference.BIT10_HDR10, patched.colorDepth)
        assertTrue(QualitySemantics.validateCompatibility(patched).isEmpty())
    }

    @Test
    fun trueColorWithHdr10ComboWarnsAndPrioritizesSdrFallbackOverCodecSwitch() {
        val input = QualityProfileInput(
            codec = StreamCodecPreference.H264,
            chroma = StreamChromaPreference.YUV444,
            colorDepth = StreamColorDepthPreference.BIT10_HDR10,
            bitrateKbps = 12_000,
            maxWidth = 1920,
            fps = 60,
        )

        val issues = QualitySemantics.validateCompatibility(input)
        val ids = issues.map { it.id }
        assertTrue(ids.contains(QualityIssueId.HDR_NEEDS_HEVC_OR_AV1))
        assertTrue(ids.contains(QualityIssueId.TRUE_COLOR_HDR_COMBO))

        val patched = QualitySemantics.applyRecommendedPatch(input, issues)
        // Drops HDR10 -> SDR 8-bit while keeping H.264 untouched
        assertEquals(StreamCodecPreference.H264, patched.codec)
        assertEquals(StreamChromaPreference.YUV444, patched.chroma)
        assertEquals(StreamColorDepthPreference.BIT8, patched.colorDepth)
        assertTrue(QualitySemantics.validateCompatibility(patched).isEmpty())
    }

    @Test
    fun trueColorLowBitrateAndLowResolutionEmitInfoHintsAndPatchCleanly() {
        val input = QualityProfileInput(
            codec = StreamCodecPreference.H264,
            chroma = StreamChromaPreference.YUV444,
            colorDepth = StreamColorDepthPreference.BIT8,
            bitrateKbps = 4000,
            maxWidth = 1280,
            fps = 60,
        )

        val issues = QualitySemantics.validateCompatibility(input)
        assertEquals(2, issues.size)
        assertEquals(
            setOf(QualityIssueId.TRUE_COLOR_LOW_BITRATE, QualityIssueId.TRUE_COLOR_LOW_RESOLUTION),
            issues.map { it.id }.toSet(),
        )
        assertTrue(issues.all { it.severity == QualityIssueSeverity.INFO })

        val patched = QualitySemantics.applyRecommendedPatch(input, issues)
        assertEquals(12_000, patched.bitrateKbps)
        assertEquals(1920, patched.maxWidth)
        assertTrue(QualitySemantics.validateCompatibility(patched).isEmpty())

        // Original resolution (maxWidth == 0) must NOT warn about low resolution
        val nativeRes = input.copy(bitrateKbps = 10_000, maxWidth = 0)
        assertTrue(QualitySemantics.validateCompatibility(nativeRes).isEmpty())
    }

    @Test
    fun deviceSupportWarnsOnUnsupportedCodecAndUnsupportedTenBit() {
        val noAv1No10Bit = DeviceCodecSupportSummary(
            h264 = true,
            h265 = true,
            av1 = false,
            h265TenBit = false,
            av1TenBit = false,
        )

        // Unsupported AV1 + 8-bit SDR
        val av1Input = QualityProfileInput(
            codec = StreamCodecPreference.AV1,
            chroma = StreamChromaPreference.YUV420,
            colorDepth = StreamColorDepthPreference.BIT8,
            bitrateKbps = 6000,
            maxWidth = 1920,
            fps = 60,
        )
        val av1Issues = QualitySemantics.validateCompatibility(av1Input, noAv1No10Bit)
        assertEquals(listOf(QualityIssueId.DEVICE_CODEC_UNSUPPORTED), av1Issues.map { it.id })
        val av1Patched = QualitySemantics.applyRecommendedPatch(av1Input, av1Issues)
        assertEquals(StreamCodecPreference.H264, av1Patched.codec)
        assertTrue(QualitySemantics.validateCompatibility(av1Patched, noAv1No10Bit).isEmpty())

        // Supported H.265 codec but 10-bit unsupported
        val hevcHdrInput = QualityProfileInput(
            codec = StreamCodecPreference.H265,
            chroma = StreamChromaPreference.YUV420,
            colorDepth = StreamColorDepthPreference.BIT10_HDR10,
            bitrateKbps = 10_000,
            maxWidth = 1920,
            fps = 60,
        )
        val tenBitIssues = QualitySemantics.validateCompatibility(hevcHdrInput, noAv1No10Bit)
        assertEquals(listOf(QualityIssueId.DEVICE_10BIT_UNSUPPORTED), tenBitIssues.map { it.id })
        val tenBitPatched = QualitySemantics.applyRecommendedPatch(hevcHdrInput, tenBitIssues)
        assertEquals(StreamCodecPreference.H265, tenBitPatched.codec)
        assertEquals(StreamColorDepthPreference.BIT8, tenBitPatched.colorDepth)
        assertTrue(QualitySemantics.validateCompatibility(tenBitPatched, noAv1No10Bit).isEmpty())

        // Device with full H.265 10-bit support passes cleanly
        val fullHevc10 = DeviceCodecSupportSummary(
            h264 = true,
            h265 = true,
            av1 = false,
            h265TenBit = true,
            av1TenBit = false,
        )
        assertTrue(QualitySemantics.validateCompatibility(hevcHdrInput, fullHevc10).isEmpty())

        // AV1 HDR10 on H.265-10-bit-capable device falls back to H.265 while preserving HDR10
        val av1HdrInput = hevcHdrInput.copy(codec = StreamCodecPreference.AV1)
        val av1HdrIssues = QualitySemantics.validateCompatibility(av1HdrInput, fullHevc10)
        assertEquals(listOf(QualityIssueId.DEVICE_CODEC_UNSUPPORTED), av1HdrIssues.map { it.id })
        val av1HdrPatched = QualitySemantics.applyRecommendedPatch(av1HdrInput, av1HdrIssues)
        assertEquals(StreamCodecPreference.H265, av1HdrPatched.codec)
        assertEquals(StreamColorDepthPreference.BIT10_HDR10, av1HdrPatched.colorDepth)
        assertTrue(QualitySemantics.validateCompatibility(av1HdrPatched, fullHevc10).isEmpty())
    }

    @Test
    fun enforceSupportedOptionsDowngradesSdrDisplayHdr10AndUnsupportedYuv444() {
        val sdrPanelHevc10 = DeviceCodecSupportSummary(
            h264 = true,
            h265 = true,
            av1 = false,
            h265TenBit = true,
            av1TenBit = false,
            displayHdr10 = false,
            yuv444 = false,
        )

        // Decoder has HEVC 10-bit, but panel is SDR-only and no 4:4:4 decoder: must downgrade both.
        val req = QualityProfileInput(
            codec = StreamCodecPreference.H265,
            chroma = StreamChromaPreference.YUV444,
            colorDepth = StreamColorDepthPreference.BIT10_HDR10,
            bitrateKbps = 12_000,
            maxWidth = 1920,
            fps = 60,
        )
        val enforced = QualitySemantics.enforceSupportedOptions(req, sdrPanelHevc10)
        assertTrue(enforced.downgraded)
        assertEquals(StreamCodecPreference.H265, enforced.effective.codec)
        assertEquals(StreamChromaPreference.YUV420, enforced.effective.chroma)
        assertEquals(StreamColorDepthPreference.BIT8, enforced.effective.colorDepth)
        assertTrue(enforced.reasons.isNotEmpty())

        // HDR10-only request on SDR panel must warn DISPLAY_HDR10_UNSUPPORTED and downgrade to 8-bit SDR.
        val hdrOnly = req.copy(chroma = StreamChromaPreference.YUV420)
        val hdrIssues = QualitySemantics.validateCompatibility(hdrOnly, sdrPanelHevc10)
        assertEquals(listOf(QualityIssueId.DISPLAY_HDR10_UNSUPPORTED), hdrIssues.map { it.id })
        val hdrEnforced = QualitySemantics.enforceSupportedOptions(hdrOnly, sdrPanelHevc10)
        assertTrue(hdrEnforced.downgraded)
        assertEquals(StreamColorDepthPreference.BIT8, hdrEnforced.effective.colorDepth)

        // Unsupported AV1 + 4:4:4 + HDR10 downgrades all the way to H.264/HEVC SDR 4:2:0.
        val av1All = req.copy(codec = StreamCodecPreference.AV1)
        val av1Enforced = QualitySemantics.enforceSupportedOptions(av1All, sdrPanelHevc10)
        assertTrue(av1Enforced.downgraded)
        assertEquals(StreamCodecPreference.H264, av1Enforced.effective.codec)
        assertEquals(StreamChromaPreference.YUV420, av1Enforced.effective.chroma)
        assertEquals(StreamColorDepthPreference.BIT8, av1Enforced.effective.colorDepth)
    }

    @Test
    fun computeRuntimeDecoderFallbackStepsDownDeterministicallyToBaselineH264() {
        val start = QualityProfileInput(
            codec = StreamCodecPreference.AV1,
            chroma = StreamChromaPreference.YUV444,
            colorDepth = StreamColorDepthPreference.BIT10_HDR10,
            bitrateKbps = 12_000,
            maxWidth = 1920,
            fps = 60,
        )

        val step1 = QualitySemantics.computeRuntimeDecoderFallback(start)!!
        assertEquals(StreamCodecPreference.AV1, step1.codec)
        assertEquals(StreamChromaPreference.YUV420, step1.chroma)
        assertEquals(StreamColorDepthPreference.BIT8, step1.colorDepth)

        val step2 = QualitySemantics.computeRuntimeDecoderFallback(step1)!!
        assertEquals(StreamCodecPreference.H264, step2.codec)
        assertEquals(StreamChromaPreference.YUV420, step2.chroma)
        assertEquals(StreamColorDepthPreference.BIT8, step2.colorDepth)

        // Already at baseline H.264 4:2:0 8-bit -> no further fallback.
        assertNull(QualitySemantics.computeRuntimeDecoderFallback(step2))

        // H.264 4:4:4 -> H.264 4:2:0 -> null
        val h264TrueColor = start.copy(
            codec = StreamCodecPreference.H264,
            chroma = StreamChromaPreference.YUV444,
            colorDepth = StreamColorDepthPreference.BIT8,
        )
        val fallback420 = QualitySemantics.computeRuntimeDecoderFallback(h264TrueColor)!!
        assertEquals(StreamCodecPreference.H264, fallback420.codec)
        assertEquals(StreamChromaPreference.YUV420, fallback420.chroma)
        assertNull(QualitySemantics.computeRuntimeDecoderFallback(fallback420))
    }

    @Test
    fun serverSwitchPolicyForcesCredentialClearAndReloginOnDifferentServer() {
        val changed = SignalingServerSwitchPolicy.evaluate(
            previousRawUrl = "wss://server-a.example.com/ws",
            requestedRawUrl = "https://server-b.example.com",
            allowCleartextLocalDev = false,
        )
        assertTrue(changed.valid)
        assertEquals("wss://server-b.example.com/ws", changed.normalizedUrl)
        assertTrue(changed.serverChanged)
        assertTrue(changed.mustClearCredentialsAndForceRelogin)

        // Equivalent URL forms must NOT trigger forced logout.
        val sameServer = SignalingServerSwitchPolicy.evaluate(
            previousRawUrl = "wss://server-a.example.com/ws",
            requestedRawUrl = "https://server-a.example.com/",
            allowCleartextLocalDev = false,
        )
        assertTrue(sameServer.valid)
        assertFalse(sameServer.serverChanged)
        assertFalse(sameServer.mustClearCredentialsAndForceRelogin)

        // Release builds must reject cleartext ws:// server switches.
        val cleartextRejected = SignalingServerSwitchPolicy.evaluate(
            previousRawUrl = "wss://server-a.example.com/ws",
            requestedRawUrl = "ws://192.168.1.10:9000/ws",
            allowCleartextLocalDev = false,
        )
        assertFalse(cleartextRejected.valid)
        assertNull(cleartextRejected.normalizedUrl)
    }
}
