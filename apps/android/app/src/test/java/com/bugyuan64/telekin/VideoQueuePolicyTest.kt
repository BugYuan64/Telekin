package com.bugyuan64.telekin

import com.bugyuan64.telekin.media.EncodedAu
import com.bugyuan64.telekin.media.LocalVideoCodecCap
import com.bugyuan64.telekin.media.MIME_VIDEO_AV1
import com.bugyuan64.telekin.media.MIME_VIDEO_AVC
import com.bugyuan64.telekin.media.MIME_VIDEO_HEVC
import com.bugyuan64.telekin.media.SurfaceDetachCoordinator
import com.bugyuan64.telekin.media.VideoAuQueue
import com.bugyuan64.telekin.media.VideoDecodeRecoveryTracker
import com.bugyuan64.telekin.media.VideoDecoderController
import com.bugyuan64.telekin.media.summarizeSupportedCodecs
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VideoQueuePolicyTest {

    private fun makeAu(
        ptsUs: Long,
        isKeyframe: Boolean,
        receivedAtMs: Long,
    ): EncodedAu = EncodedAu(
        data = byteArrayOf(0, 0, 0, 1, if (isKeyframe) 0x65 else 0x41),
        ptsUs = ptsUs,
        isKeyframe = isKeyframe,
        codecMime = MIME_VIDEO_AVC,
        width = 1280,
        height = 720,
        receivedAtMs = receivedAtMs,
    )

    @Test
    fun defaultQueueToleratesTurnAndWanJitterBursts() {
        assertEquals(4, VideoAuQueue.DEFAULT_MAX_DEPTH)
        assertEquals(350L, VideoAuQueue.DEFAULT_STALE_DELTA_THRESHOLD_MS)
    }

    @Test
    fun enforcesDepth2CapAndDropsOldestNonKeyframe() {
        val queue = VideoAuQueue(maxDepth = 2, staleDeltaThresholdMs = 120L)
        queue.offer(makeAu(ptsUs = 100L, isKeyframe = false, receivedAtMs = 1_000L))
        queue.offer(makeAu(ptsUs = 200L, isKeyframe = false, receivedAtMs = 1_016L))
        queue.offer(makeAu(ptsUs = 300L, isKeyframe = false, receivedAtMs = 1_032L))

        assertEquals(2, queue.size)
        assertEquals(1L, queue.droppedOverflow)

        val first = queue.poll(nowMs = 1_040L)
        val second = queue.poll(nowMs = 1_040L)
        assertEquals(200L, first?.ptsUs)
        assertEquals(300L, second?.ptsUs)
        assertNull(queue.poll(nowMs = 1_040L))
    }

    @Test
    fun alwaysPreservesLatestKeyframeOverDeltaFrames() {
        val queue = VideoAuQueue(maxDepth = 2, staleDeltaThresholdMs = 120L)
        queue.offer(makeAu(ptsUs = 1_000L, isKeyframe = true, receivedAtMs = 500L))
        queue.offer(makeAu(ptsUs = 1_016L, isKeyframe = false, receivedAtMs = 516L))
        queue.offer(makeAu(ptsUs = 1_032L, isKeyframe = false, receivedAtMs = 532L))
        queue.offer(makeAu(ptsUs = 1_048L, isKeyframe = false, receivedAtMs = 548L))

        assertEquals(2, queue.size)
        assertEquals(2L, queue.droppedOverflow)

        val first = queue.poll(nowMs = 560L)
        val second = queue.poll(nowMs = 560L)
        assertNotNull(first)
        assertTrue("Expected keyframe to be preserved", first!!.isKeyframe)
        assertEquals(1_000L, first.ptsUs)
        assertEquals(1_048L, second?.ptsUs)
    }

    @Test
    fun keepsNewestKeyframeWhenMultipleKeyframesArrive() {
        val queue = VideoAuQueue(maxDepth = 2, staleDeltaThresholdMs = 120L)
        queue.offer(makeAu(ptsUs = 100L, isKeyframe = true, receivedAtMs = 100L))
        queue.offer(makeAu(ptsUs = 200L, isKeyframe = true, receivedAtMs = 200L))
        queue.offer(makeAu(ptsUs = 300L, isKeyframe = false, receivedAtMs = 216L))

        assertEquals(2, queue.size)
        val first = queue.poll(nowMs = 230L)
        val second = queue.poll(nowMs = 230L)
        assertTrue(first!!.isKeyframe)
        assertEquals(200L, first.ptsUs)
        assertEquals(300L, second?.ptsUs)
    }

    @Test
    fun dropsStaleDeltasOlderThanExplicitThresholdButNeverDropsStaleKeyframes() {
        val queue = VideoAuQueue(maxDepth = 2, staleDeltaThresholdMs = 120L)

        // Stale delta (age = 150ms > 120ms) + fresh delta (age = 50ms <= 120ms)
        queue.offer(makeAu(ptsUs = 100L, isKeyframe = false, receivedAtMs = 1_000L))
        queue.offer(makeAu(ptsUs = 200L, isKeyframe = false, receivedAtMs = 1_100L))

        val polled = queue.poll(nowMs = 1_150L)
        assertNotNull(polled)
        assertEquals(200L, polled!!.ptsUs)
        assertEquals(1L, queue.droppedStale)
        assertNull(queue.poll(nowMs = 1_150L))

        // Stale keyframe (age = 500ms > 120ms) must NOT be dropped as stale
        queue.offer(makeAu(ptsUs = 300L, isKeyframe = true, receivedAtMs = 1_000L))
        val keyframe = queue.poll(nowMs = 1_500L)
        assertNotNull(keyframe)
        assertTrue(keyframe!!.isKeyframe)
        assertEquals(300L, keyframe.ptsUs)
        assertEquals(1L, queue.droppedStale)
    }

    @Test
    fun requeueFrontKeepsRejectedKeyframeAheadOfSubsequentPFrames() {
        val queue = VideoAuQueue(maxDepth = 2, staleDeltaThresholdMs = 120L)
        val keyframe = makeAu(ptsUs = 1_000L, isKeyframe = true, receivedAtMs = 500L)
        val delta1 = makeAu(ptsUs = 1_016L, isKeyframe = false, receivedAtMs = 516L)

        queue.offer(keyframe)
        queue.offer(delta1)

        // Simulate poll + dequeueInputBuffer < 0 for the keyframe while delta1 remains queued.
        val polledKeyframe = queue.poll(nowMs = 520L)
        assertEquals(keyframe, polledKeyframe)
        queue.requeueFront(polledKeyframe!!)

        assertEquals(2, queue.size)
        assertEquals(0L, queue.droppedOverflow)

        val first = queue.poll(nowMs = 524L)
        val second = queue.poll(nowMs = 524L)
        assertNotNull(first)
        assertTrue("Requeued keyframe must be decoded ahead of delta1", first!!.isKeyframe)
        assertEquals(1_000L, first.ptsUs)
        assertEquals(1_016L, second?.ptsUs)
    }

    @Test
    fun requeueFrontWhenFullEvictsTailDeltaAndPreservesNewerKeyframe() {
        val queue = VideoAuQueue(maxDepth = 2, staleDeltaThresholdMs = 120L)
        val keyframe = makeAu(ptsUs = 1_000L, isKeyframe = true, receivedAtMs = 500L)
        val delta1 = makeAu(ptsUs = 1_016L, isKeyframe = false, receivedAtMs = 516L)
        val delta2 = makeAu(ptsUs = 1_032L, isKeyframe = false, receivedAtMs = 532L)

        queue.offer(delta1)
        queue.offer(delta2)
        queue.requeueFront(keyframe)

        assertEquals(2, queue.size)
        assertEquals(1L, queue.droppedOverflow)
        assertEquals(1_000L, queue.poll(nowMs = 540L)?.ptsUs)
        assertEquals(1_016L, queue.poll(nowMs = 540L)?.ptsUs)

        // If a newer keyframe is already queued at max capacity, do not overwrite it with an older one.
        val newerKf = makeAu(ptsUs = 2_000L, isKeyframe = true, receivedAtMs = 600L)
        val delta3 = makeAu(ptsUs = 2_016L, isKeyframe = false, receivedAtMs = 616L)
        queue.offer(newerKf)
        queue.offer(delta3)
        queue.requeueFront(keyframe)

        assertEquals(2_000L, queue.poll(nowMs = 620L)?.ptsUs)
        assertEquals(2_016L, queue.poll(nowMs = 620L)?.ptsUs)
    }

    @Test
    fun recoveryTrackerLocksOnOverflowAndClearsOnKeyframe() {
        val queue = VideoAuQueue(maxDepth = 2, staleDeltaThresholdMs = 120L)
        val tracker = VideoDecodeRecoveryTracker(initialWaitingForKeyframe = true)

        val initialKf = makeAu(ptsUs = 100L, isKeyframe = true, receivedAtMs = 100L)
        assertTrue(tracker.shouldFeedFrame(initialKf))
        tracker.onFrameQueued(initialKf)
        assertFalse(tracker.waitingForKeyframe)

        // Cause a queue overflow drop among P-frames.
        queue.offer(makeAu(ptsUs = 116L, isKeyframe = false, receivedAtMs = 116L))
        queue.offer(makeAu(ptsUs = 132L, isKeyframe = false, receivedAtMs = 132L))
        queue.offer(makeAu(ptsUs = 148L, isKeyframe = false, receivedAtMs = 148L))
        assertEquals(1L, queue.droppedOverflow)

        val shouldRequestKf = tracker.observeOverflow(queue.droppedOverflow)
        assertTrue("Overflow drop must trigger keyframe request", shouldRequestKf)
        assertTrue("Overflow drop must lock waitingForKeyframe", tracker.waitingForKeyframe)
        assertFalse("Same overflow count must not re-trigger", tracker.observeOverflow(queue.droppedOverflow))

        // Non-keyframes while waiting must be skipped without feeding codec.
        val orphanedDelta = queue.poll(nowMs = 150L)!!
        assertFalse(orphanedDelta.isKeyframe)
        assertFalse(tracker.shouldFeedFrame(orphanedDelta))
        assertTrue(tracker.waitingForKeyframe)

        // Arrival of a fresh keyframe clears waitingForKeyframe once queued.
        val recoveryKf = makeAu(ptsUs = 200L, isKeyframe = true, receivedAtMs = 200L)
        assertTrue(tracker.shouldFeedFrame(recoveryKf))
        tracker.onFrameQueued(recoveryKf)
        assertFalse(tracker.waitingForKeyframe)

        // Subsequent P-frame after fresh keyframe is eligible again.
        val nextDelta = makeAu(ptsUs = 216L, isKeyframe = false, receivedAtMs = 216L)
        assertTrue(tracker.shouldFeedFrame(nextDelta))
    }

    @Test
    fun recoveryTrackerLocksOnSaturatedInputBufferPFrameDropAndStaleDrop() {
        val tracker = VideoDecodeRecoveryTracker(initialWaitingForKeyframe = false)

        // Saturated input buffer on a keyframe does NOT drop chain (caller requeues at front).
        val keyframe = makeAu(ptsUs = 1_000L, isKeyframe = true, receivedAtMs = 1_000L)
        assertFalse(tracker.onInputBufferUnavailable(keyframe))
        assertFalse(tracker.waitingForKeyframe)

        // Saturated input buffer on a P-frame MUST lock waitingForKeyframe and request keyframe.
        val droppedPFrame = makeAu(ptsUs = 1_016L, isKeyframe = false, receivedAtMs = 1_016L)
        assertTrue(tracker.onInputBufferUnavailable(droppedPFrame))
        assertTrue(tracker.waitingForKeyframe)

        // Next P-frame must be skipped until a keyframe arrives.
        val nextPFrame = makeAu(ptsUs = 1_032L, isKeyframe = false, receivedAtMs = 1_032L)
        assertFalse(tracker.shouldFeedFrame(nextPFrame))

        // Keyframe clears waiting state.
        val freshKf = makeAu(ptsUs = 1_050L, isKeyframe = true, receivedAtMs = 1_050L)
        assertTrue(tracker.shouldFeedFrame(freshKf))
        tracker.onFrameQueued(freshKf)
        assertFalse(tracker.waitingForKeyframe)

        // Stale delta drop also locks waitingForKeyframe and requests keyframe.
        assertTrue(tracker.observeStaleDrop(droppedStaleDelta = true))
        assertTrue(tracker.waitingForKeyframe)
    }

    @Test
    fun extractsInlineHevcVpsSpsPpsInCanonicalOrder() {
        val vps = byteArrayOf(0, 0, 0, 1, 0x40, 0x01, 0x0C, 0x01)
        val sps = byteArrayOf(0, 0, 0, 1, 0x42, 0x01, 0x01, 0x60)
        val pps = byteArrayOf(0, 0, 1, 0x44, 0x01, 0xC1.toByte())
        val idr = byteArrayOf(0, 0, 0, 1, 0x26, 0x01, 0xAF.toByte(), 0x11)

        // Place SPS before VPS to verify canonical VPS + SPS + PPS concatenation.
        val bitstream = sps + vps + pps + idr
        val extracted = VideoDecoderController.extractHevcParameterSets(bitstream)

        assertArrayEquals(vps + sps + pps, extracted)
    }

    @Test
    fun summarizesSupportedVideoCodecsConsistently() {
        val summary = summarizeSupportedCodecs(
            listOf(
                LocalVideoCodecCap(
                    mimeType = MIME_VIDEO_AVC,
                    decoderName = "c2.qti.avc.decoder",
                    maxWidth = 3840,
                    maxHeight = 2160,
                    maxFps = 120,
                    hardwareAccelerated = true,
                    supportsLowLatency = true,
                    supports10Bit = false,
                    supportsYuv444 = true,
                ),
                LocalVideoCodecCap(
                    mimeType = MIME_VIDEO_HEVC,
                    decoderName = "c2.qti.hevc.decoder",
                    maxWidth = 3840,
                    maxHeight = 2160,
                    maxFps = 120,
                    hardwareAccelerated = true,
                    supportsLowLatency = true,
                    supports10Bit = true,
                ),
                LocalVideoCodecCap(
                    mimeType = MIME_VIDEO_AV1,
                    decoderName = "c2.android.av1.decoder",
                    maxWidth = 1920,
                    maxHeight = 1080,
                    maxFps = 60,
                    hardwareAccelerated = false,
                    supportsLowLatency = false,
                    supports10Bit = true,
                ),
            ),
        )

        assertTrue(summary.supportsAvc)
        assertTrue(summary.supportsHevc)
        assertTrue(summary.supportsAv1)
        assertTrue(summary.hasHardwareAvc)
        assertTrue(summary.hasHardwareHevc)
        assertFalse(summary.hasHardwareAv1)
        assertTrue(summary.supports10Bit)
        assertTrue(summary.supportsYuv444)
        assertTrue(summary.supports10BitForMime(MIME_VIDEO_HEVC))
        assertTrue(summary.supportsYuv444ForMime(MIME_VIDEO_AVC))
        assertFalse(summary.supportsYuv444ForMime(MIME_VIDEO_HEVC))
        assertEquals("H.264(HW/4:4:4) · HEVC(HW/10bit) · AV1(SW/10bit)", summary.displayLabel)
    }

    @Test
    fun surfaceDetachCoordinatorPreventsStaleRotationDetachAndInvalidatesOnTimeout() {
        val coord = SurfaceDetachCoordinator()
        val surfaceA = 1001
        val surfaceB = 2002

        // 1. Attach A, commit on worker, verify valid.
        val genA = coord.onAttachRequested(surfaceA)
        assertTrue(coord.canCommitAttach(surfaceA, genA))
        coord.markAttached(surfaceA)
        assertTrue(coord.isSurfaceValidForCodec(surfaceA))

        // 2. Rapid rotation: detach A completes, then attach B commits.
        coord.onDetachRequested(surfaceA)
        assertTrue(coord.surfaceDetaching)
        assertFalse(coord.isSurfaceValidForCodec(surfaceA))
        assertTrue(coord.onWorkerHandleDetach(surfaceA))
        coord.onWorkerFinishDetach(released = false)
        assertFalse(coord.surfaceDetaching)
        assertNull(coord.activeSurfaceIdentity())

        val genB = coord.onAttachRequested(surfaceB)
        assertTrue(coord.canCommitAttach(surfaceB, genB))
        coord.markAttached(surfaceB)
        assertTrue(coord.isSurfaceValidForCodec(surfaceB))

        // 3. Stale detach(A) from old Activity onDispose must NOT release active surface B.
        coord.onDetachRequested(surfaceA)
        assertFalse(coord.onWorkerHandleDetach(surfaceA))
        coord.onWorkerFinishDetach(released = false)
        assertEquals(surfaceB, coord.activeSurfaceIdentity())
        assertTrue(coord.isSurfaceValidForCodec(surfaceB))

        // 4. Detach timeout permanently invalidates B so any in-flight configure/render aborts.
        coord.onDetachRequested(surfaceB)
        coord.onDetachTimedOut(surfaceB)
        assertEquals(1, coord.timedOutDetachCount)
        assertFalse(coord.isSurfaceValidForCodec(surfaceB))
        assertTrue(coord.onWorkerHandleDetach(surfaceB))
        coord.onWorkerFinishDetach(released = false)
        assertNull(coord.activeSurfaceIdentity())

        // 5. Detach requested BEFORE queued attach runs cancels the stale attach.
        val surfaceC = 3003
        val genC = coord.onAttachRequested(surfaceC)
        coord.onDetachRequested(surfaceC)
        assertFalse(coord.canCommitAttach(surfaceC, genC))
        assertFalse(coord.onWorkerHandleDetach(surfaceC))
        coord.onWorkerFinishDetach(released = false)
        assertFalse(coord.canCommitAttach(surfaceC, genC))
    }
}
