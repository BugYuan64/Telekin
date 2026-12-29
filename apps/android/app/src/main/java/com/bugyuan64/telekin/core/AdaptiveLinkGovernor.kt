package com.bugyuan64.telekin.core

import uniffi.telekin_core.FfiStreamOptions

/**
 * 运行期链路自适应码率/分辨率调节器（仅影响下发给主机的运行时副本，不修改用户偏好设置）。
 *
 * 背景：自建 TURN 中继服务器的公网出方向带宽有限（实测北京 VPS 出方向约 5 Mbps），
 * 若原画目标码率（26 Mbps）经 TURN 推流会造成 5 倍带宽溢出与严重 RTP 丢包，导致解码端反复丢 P 等 IDR。
 * 本治理器在 TURN 链路自动约束初始码率上限，并按实测每秒丢包增量做“快降慢升”防抖调节。
 */
class AdaptiveLinkGovernor(
    private val relayInitialBitrateCapKbps: Int = 3_600,
    private val minBitrateKbps: Int = 1_200,
    private val lossDropThresholdPerSec: Long = 30L,
    private val lossCleanThresholdPerSec: Long = 5L,
) {
    private var lastPacketsLost: ULong? = null
    private var lastLossCheckMs: Long = 0L
    private var highLossWindows = 0
    private var cleanWindows = 0
    private var lastSentBitrateKbps: Int? = null
    private var lastSentMaxWidth: Int? = null
    private var lastApplyAtMs: Long = 0L
    private var runtimeBitrateKbps: Int? = null
    private var runtimeMaxWidth: Int? = null
    private var lastIcePath: String? = null

    fun reset() {
        lastPacketsLost = null
        lastLossCheckMs = 0L
        highLossWindows = 0
        cleanWindows = 0
        lastSentBitrateKbps = null
        lastSentMaxWidth = null
        lastApplyAtMs = 0L
        runtimeBitrateKbps = null
        runtimeMaxWidth = null
        lastIcePath = null
    }

    /**
     * 每秒接收一次遥测，返回本次应该下发给主机的 `FfiStreamOptions`（若无需调整则返回 `null`）。
     *
     * 注意：返回值相对 [base] 的码率/宽度可能不同，但 [FfiStreamOptions.qualityTier] 与 [FfiStreamOptions.fps]
     * 保持不变，避免与主机端用户画质档位显示脱节。
     */
    fun onTelemetry(
        base: FfiStreamOptions,
        measuredBitrateKbps: Int,
        packetsLost: ULong,
        icePath: String,
        nowMs: Long,
    ): FfiStreamOptions? {
        val isRelay = icePath.equals("relay", ignoreCase = true) || icePath.equals("turn", ignoreCase = true)
        // 链路从 TURN 切到直连（或反之）时立即重算初始预算并下发一次。
        val pathChanged = lastIcePath != null && lastIcePath != icePath && lastSentBitrateKbps != null
        lastIcePath = icePath

        // 若用户主动修改了目标码率或分辨率，优先以用户新目标作为预算基准。
        val baseBitrate = base.bitrateKbps.toInt()
        val prevLastSent = lastSentBitrateKbps
        if (prevLastSent != null) {
            val userBaseChanged = baseBitrate != lastBaseBitrate || base.maxWidth != lastBaseMaxWidth
            if (userBaseChanged) {
                highLossWindows = 0
                cleanWindows = 0
            }
        }
        lastBaseBitrate = baseBitrate
        lastBaseMaxWidth = base.maxWidth

        // 计算每秒丢包增量（基于真实时间间隔换算）。
        val deltaLost = if (lastPacketsLost != null && nowMs > lastLossCheckMs) {
            val d = (packetsLost.toLong() - lastPacketsLost!!.toLong()).coerceAtLeast(0L)
            (d * 1000L / (nowMs - lastLossCheckMs)).coerceAtLeast(0L)
        } else {
            0L
        }
        lastPacketsLost = packetsLost
        lastLossCheckMs = nowMs

        val capKbps = if (isRelay) relayInitialBitrateCapKbps else Int.MAX_VALUE
        val currentRuntime = runtimeBitrateKbps
        if (currentRuntime == null || pathChanged) {
            runtimeBitrateKbps = baseBitrate.coerceAtMost(capKbps)
            runtimeMaxWidth = base.maxWidth?.toInt()
            highLossWindows = 0
            cleanWindows = 0
        } else {
            if (deltaLost > lossDropThresholdPerSec) {
                highLossWindows++
                cleanWindows = 0
            } else if (deltaLost <= lossCleanThresholdPerSec) {
                cleanWindows++
                highLossWindows = 0
            } else {
                highLossWindows = 0
                cleanWindows = 0
            }

            if (highLossWindows >= 2) {
                highLossWindows = 0
                // 向“实测接收码率 + 25% 余量”靠拢，避免盲目只按固定比例慢降。
                val targetByMeasured = if (measuredBitrateKbps in 400..Int.MAX_VALUE) {
                    (measuredBitrateKbps * 1.25).toInt() + 200
                } else {
                    (currentRuntime * 0.75).toInt()
                }
                val next = minOf((currentRuntime * 0.75).toInt(), targetByMeasured)
                    .coerceAtLeast(minBitrateKbps)
                    .coerceAtMost(currentRuntime)
                runtimeBitrateKbps = next

                // 码率已触底仍持续丢包时，逐级下调编码宽度（保持用户质量档位名不变）。
                if (next <= minBitrateKbps + 100) {
                    val mw = runtimeMaxWidth
                    runtimeMaxWidth = when {
                        mw == null || mw <= 0 -> mw
                        mw > 1920 -> 1920
                        mw > 1280 -> 1280
                        else -> mw
                    }
                }
            } else if (cleanWindows >= 15) {
                cleanWindows = 0
                val upper = minOf(baseBitrate, capKbps)
                val recovered = ((currentRuntime * 1.10).toInt()).coerceAtMost(upper)
                runtimeBitrateKbps = recovered
                // 若原先因丢包下调了分辨率且链路持续健康，在码率恢复到上限附近后尝试恢复用户宽度。
                val userWidth = base.maxWidth?.toInt()
                if (userWidth != null && runtimeMaxWidth != null &&
                    recovered >= (upper * 0.85).toInt() &&
                    measuredBitrateKbps >= (recovered * 0.7).toInt()
                ) {
                    runtimeMaxWidth = userWidth
                }
            }
        }

        val nextBitrate = runtimeBitrateKbps ?: baseBitrate
        val nextMaxWidth = runtimeMaxWidth ?: base.maxWidth?.toInt()
        val nextMaxWidthU = if (base.maxWidth != null && nextMaxWidth != null) nextMaxWidth.toUInt() else null
        val lastBr = lastSentBitrateKbps
        val lastW = lastSentMaxWidth
        val bitrateDiffPct = if (lastBr != null && lastBr > 0) {
            kotlin.math.abs(nextBitrate - lastBr) * 100 / lastBr
        } else {
            100
        }
        val widthChanged = lastW != nextMaxWidth

        // 首次（lastBr == null）立即下发一次预算收敛结果（例如 TURN 下从 26M 收敛到 3.6M）；
        // 后续只在变化幅度足够大且距上次下发 >= 4s 时下发，避免频繁重建 FFmpeg 进程。
        val shouldSend = if (pathChanged) {
            true
        } else if (lastBr == null) {
            nextBitrate != baseBitrate || nextMaxWidthU != base.maxWidth
        } else {
            (bitrateDiffPct >= 20 || widthChanged) && (nowMs - lastApplyAtMs >= 4_000L)
        }

        if (!shouldSend) return null

        lastSentBitrateKbps = nextBitrate
        lastSentMaxWidth = nextMaxWidth
        lastApplyAtMs = nowMs
        return base.copy(
            bitrateKbps = nextBitrate.toUInt(),
            maxWidth = nextMaxWidthU,
        )
    }

    private var lastBaseBitrate: Int = -1
    private var lastBaseMaxWidth: UInt? = null
}
