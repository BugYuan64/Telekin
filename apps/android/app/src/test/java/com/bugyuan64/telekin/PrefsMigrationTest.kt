package com.bugyuan64.telekin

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
