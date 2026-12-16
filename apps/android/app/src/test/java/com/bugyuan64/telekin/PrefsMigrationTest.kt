package com.bugyuan64.telekin

import com.bugyuan64.telekin.data.KeymapPresets
import com.bugyuan64.telekin.data.MobileTouchMode
import com.bugyuan64.telekin.data.SignalingUrlValidator
import com.bugyuan64.telekin.media.StreamChromaPreference
import com.bugyuan64.telekin.media.StreamCodecPreference
import com.bugyuan64.telekin.media.StreamColorDepthPreference
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PrefsMigrationTest {

    @Test
    fun mobileTouchModeContainsOnlyImmersiveAndTrackpad() {
        assertEquals(2, MobileTouchMode.entries.size)
        assertTrue(MobileTouchMode.entries.contains(MobileTouchMode.IMMERSIVE))
        assertTrue(MobileTouchMode.entries.contains(MobileTouchMode.TRACKPAD))
    }

    @Test
    fun fromPersistedMigratesLegacyModesToTrackpad() {
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted("direct"))
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted("tablet_touch"))
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted("DIRECT"))
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted("TABLET_TOUCH"))
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted(null))
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted(""))
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted("unknown_mode"))
    }

    @Test
    fun fromPersistedPreservesValidMobileTouchModes() {
        assertEquals(MobileTouchMode.IMMERSIVE, MobileTouchMode.fromPersisted("immersive"))
        assertEquals(MobileTouchMode.IMMERSIVE, MobileTouchMode.fromPersisted(" IMMERSIVE "))
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted("trackpad"))
        assertEquals(MobileTouchMode.TRACKPAD, MobileTouchMode.fromPersisted(" Trackpad "))
    }

    @Test
    fun builtinKeymapPresetsAreWellFormedAndWithinBounds() {
        for (preset in listOf(KeymapPresets.gaming(), KeymapPresets.office())) {
            assertTrue("Preset must not be empty", preset.isNotEmpty())
            val ids = preset.map { it.id }.toSet()
            assertEquals("Preset IDs must be unique", preset.size, ids.size)
            for (item in preset) {
                assertTrue(item.label.isNotBlank())
                assertTrue(item.keyCode.isNotBlank())
                assertTrue(item.xFrac in 0.04f..0.96f)
                assertTrue(item.yFrac in 0.04f..0.96f)
                assertTrue(item.sizeDp in 36f..120f)
            }
        }
    }

    @Test
    fun signalingUrlValidatorAcceptsAndNormalizesSecureUrls() {
        val fromHttps = SignalingUrlValidator.validate("https://remote.wsnbb.shop")
        assertTrue(fromHttps.valid)
        assertEquals("wss://remote.wsnbb.shop/ws", fromHttps.normalizedUrl)
        assertNull(fromHttps.error)

        val fromHttpsTrailingSlash = SignalingUrlValidator.validate("https://remote.wsnbb.shop/")
        assertTrue(fromHttpsTrailingSlash.valid)
        assertEquals("wss://remote.wsnbb.shop/ws", fromHttpsTrailingSlash.normalizedUrl)

        val fromWssWithPath = SignalingUrlValidator.validate("WSS://Remote.Example.com:8443/telekin/")
        assertTrue(fromWssWithPath.valid)
        assertEquals("wss://remote.example.com:8443/telekin/ws", fromWssWithPath.normalizedUrl)

        val alreadyWsPath = SignalingUrlValidator.validate("wss://remote.wsnbb.shop/ws/")
        assertTrue(alreadyWsPath.valid)
        assertEquals("wss://remote.wsnbb.shop/ws", alreadyWsPath.normalizedUrl)
    }

    @Test
    fun signalingUrlValidatorEnforcesCleartextSecurityPolicy() {
        // Remote ws:// is always rejected in release and dev
        val remoteWsRelease = SignalingUrlValidator.validate("ws://remote.example.com/ws", allowCleartextLocalDev = false)
        assertFalse(remoteWsRelease.valid)
        assertEquals(SignalingUrlValidator.CLEARTEXT_REJECTED_ERROR, remoteWsRelease.error)

        val remoteWsDev = SignalingUrlValidator.validate("ws://remote.example.com/ws", allowCleartextLocalDev = true)
        assertFalse(remoteWsDev.valid)
        assertEquals(SignalingUrlValidator.CLEARTEXT_REJECTED_ERROR, remoteWsDev.error)

        // LAN IP cleartext is rejected even when allowCleartextLocalDev = true
        val lanDev = SignalingUrlValidator.validate("ws://192.168.1.5:9000", allowCleartextLocalDev = true)
        assertFalse(lanDev.valid)
        assertEquals(SignalingUrlValidator.CLEARTEXT_REJECTED_ERROR, lanDev.error)

        // Spoofed localhost subdomain is rejected
        val spoofedHost = SignalingUrlValidator.validate("ws://localhost.evil.com/ws", allowCleartextLocalDev = true)
        assertFalse(spoofedHost.valid)
        assertEquals(SignalingUrlValidator.CLEARTEXT_REJECTED_ERROR, spoofedHost.error)

        // Emulator / loopback cleartext rejected when allowCleartextLocalDev = false
        val emuRelease = SignalingUrlValidator.validate("ws://10.0.2.2:9000/ws", allowCleartextLocalDev = false)
        assertFalse(emuRelease.valid)
        assertEquals(SignalingUrlValidator.CLEARTEXT_REJECTED_ERROR, emuRelease.error)

        // Emulator / loopback cleartext accepted ONLY when allowCleartextLocalDev = true
        val emuDev = SignalingUrlValidator.validate("ws://10.0.2.2:9000/ws", allowCleartextLocalDev = true)
        assertTrue(emuDev.valid)
        assertEquals("ws://10.0.2.2:9000/ws", emuDev.normalizedUrl)

        val localhostHttp = SignalingUrlValidator.validate("http://localhost:9000/", allowCleartextLocalDev = true)
        assertTrue(localhostHttp.valid)
        assertEquals("ws://localhost:9000/ws", localhostHttp.normalizedUrl)

        val loopbackWs = SignalingUrlValidator.validate("ws://127.0.0.1:9000", allowCleartextLocalDev = true)
        assertTrue(loopbackWs.valid)
        assertEquals("ws://127.0.0.1:9000/ws", loopbackWs.normalizedUrl)
    }

    @Test
    fun signalingUrlValidatorRejectsMalformedInputs() {
        assertFalse(SignalingUrlValidator.validate("").valid)
        assertFalse(SignalingUrlValidator.validate("   ").valid)
        assertFalse(SignalingUrlValidator.validate("remote.example.com/ws").valid)
        assertFalse(SignalingUrlValidator.validate("ftp://remote.example.com/ws").valid)
        assertFalse(SignalingUrlValidator.validate("wss://").valid)
        assertFalse(SignalingUrlValidator.validate("wss:///ws").valid)
        assertFalse(SignalingUrlValidator.validate("wss://remote.example.com /ws").valid)
        assertFalse(SignalingUrlValidator.validate("wss://user:pass@remote.example.com/ws").valid)
        assertFalse(SignalingUrlValidator.validate("wss://remote.example.com:0/ws").valid)
    }

    @Test
    fun qualityPreferenceEnumsMigratePersistedValuesSafely() {
        assertEquals(StreamCodecPreference.H264, StreamCodecPreference.fromPersisted(null))
        assertEquals(StreamCodecPreference.H264, StreamCodecPreference.fromPersisted("unknown"))
        assertEquals(StreamCodecPreference.H264, StreamCodecPreference.fromPersisted("h264"))
        assertEquals(StreamCodecPreference.H265, StreamCodecPreference.fromPersisted("H265"))
        assertEquals(StreamCodecPreference.H265, StreamCodecPreference.fromPersisted("hevc"))
        assertEquals(StreamCodecPreference.AV1, StreamCodecPreference.fromPersisted(" av1 "))

        assertEquals(StreamChromaPreference.YUV420, StreamChromaPreference.fromPersisted(null))
        assertEquals(StreamChromaPreference.YUV420, StreamChromaPreference.fromPersisted("unknown"))
        assertEquals(StreamChromaPreference.YUV420, StreamChromaPreference.fromPersisted("yuv420"))
        assertEquals(StreamChromaPreference.YUV444, StreamChromaPreference.fromPersisted("YUV444"))
        assertEquals(StreamChromaPreference.YUV444, StreamChromaPreference.fromPersisted("4:4:4"))

        assertEquals(StreamColorDepthPreference.BIT8, StreamColorDepthPreference.fromPersisted(null))
        assertEquals(StreamColorDepthPreference.BIT8, StreamColorDepthPreference.fromPersisted("unknown"))
        assertEquals(StreamColorDepthPreference.BIT8, StreamColorDepthPreference.fromPersisted("bit8"))
        assertEquals(StreamColorDepthPreference.BIT10_HDR10, StreamColorDepthPreference.fromPersisted("bit10_hdr10"))
        assertEquals(StreamColorDepthPreference.BIT10_HDR10, StreamColorDepthPreference.fromPersisted("HDR10"))
    }
}
