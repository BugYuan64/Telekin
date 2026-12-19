package com.bugyuan64.telekin

import com.bugyuan64.telekin.data.MobileTouchMode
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
