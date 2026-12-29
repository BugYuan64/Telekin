package com.bugyuan64.telekin

import com.bugyuan64.telekin.core.AdaptiveLinkGovernor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.telekin_core.FfiAudioProcessingMode
import uniffi.telekin_core.FfiChromaSubsampling
import uniffi.telekin_core.FfiColorDepth
import uniffi.telekin_core.FfiQualityTier
import uniffi.telekin_core.FfiStreamOptions
import uniffi.telekin_core.FfiVideoCodec

class AdaptiveLinkGovernorTest {
    private fun options(bitrate: Int = 26_000, maxWidth: Int? = null): FfiStreamOptions = FfiStreamOptions(
        fps = 60u,
        bitrateKbps = bitrate.toUInt(),
        qualityTier = FfiQualityTier.NATIVE,
        maxWidth = maxWidth?.toUInt(),
        monitorIndex = 0u,
        audioEnabled = true,
        codec = FfiVideoCodec.H264,
        chroma = FfiChromaSubsampling.YUV420,
        colorDepth = FfiColorDepth.BIT8,
        embedCursor = false,
        audioProcessingMode = FfiAudioProcessingMode.VOICE_AEC,
        muteHostAudio = false,
    )

    @Test
    fun lanLinkKeepsUserTargetBitrateWithoutAdjustment() {
        val gov = AdaptiveLinkGovernor()
        val out = gov.onTelemetry(
            base = options(bitrate = 26_000),
            measuredBitrateKbps = 12_000,
            packetsLost = 0uL,
            icePath = "lan",
            nowMs = 1_000L,
        )
        assertNull("LAN 链路默认无需调整码率", out)
    }

    @Test
    fun relayLinkClampsInitial26MbpsToSafeRelayBudget() {
        val gov = AdaptiveLinkGovernor(relayInitialBitrateCapKbps = 3_600)
        val out = gov.onTelemetry(
            base = options(bitrate = 26_000, maxWidth = null),
            measuredBitrateKbps = 1_400,
            packetsLost = 0uL,
            icePath = "relay",
            nowMs = 1_000L,
        )
        assertNotNull("TURN 中继下必须把 26 Mbps 初始目标收敛到中继安全预算", out)
        assertEquals(3_600.toUInt(), out!!.bitrateKbps)
        assertEquals(60u, out.fps)
    }

    @Test
    fun sustainedPacketLossStepsDownBitrateThenSlowlyRecovers() {
        val gov = AdaptiveLinkGovernor(relayInitialBitrateCapKbps = 3_600)
        // 首次收敛到 3600 kbps。
        val first = gov.onTelemetry(options(), 1_500, 0uL, "relay", 1_000L)!!
        assertEquals(3_600u, first.bitrateKbps)

        // 连续 2 秒大量丢包：第二次丢包窗口应触发降码率，但受 4s 节流影响在 6s 前不下发。
        assertNull(gov.onTelemetry(options(), 1_200, 50uL, "relay", 2_000L))
        assertNull(gov.onTelemetry(options(), 1_000, 130uL, "relay", 3_000L))

        // 时间推进超过 4s 后再遇到一次丢包窗口（累计超过节流间隔且仍丢包）：允许下发。
        val dropped = gov.onTelemetry(options(), 800, 260uL, "relay", 5_500L)
        assertNotNull(dropped)
        assertTrue(dropped!!.bitrateKbps < 3_600u)
        assertTrue(dropped.bitrateKbps.toInt() >= 1_200)
    }

    @Test
    fun recoveryPathDoesNotMutateUserPreferences() {
        val gov = AdaptiveLinkGovernor(relayInitialBitrateCapKbps = 3_600)
        val base = options(bitrate = 26_000)
        val initial = gov.onTelemetry(base, 2_000, 0uL, "relay", 1_000L)!!
        // 持续干净 16 秒缓慢回升，但始终不超过用户目标 26000 与中继上限 3600。
        var last = initial
        for (sec in 2L..20L) {
            val out = gov.onTelemetry(base, 3_200, 0uL, "relay", sec * 1_000L)
            if (out != null) last = out
        }
        assertEquals(26_000u, base.bitrateKbps)
        assertTrue(last.bitrateKbps <= 3_600u)
    }
}
