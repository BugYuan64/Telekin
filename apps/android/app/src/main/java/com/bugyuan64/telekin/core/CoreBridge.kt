package com.bugyuan64.telekin.core

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.OpenableColumns
import android.util.Log
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.core.content.ContextCompat
import com.bugyuan64.telekin.BuildConfig
import com.bugyuan64.telekin.data.BoundHostInfo
import com.bugyuan64.telekin.data.ControllerIdentity
import com.bugyuan64.telekin.data.PairingStore
import com.bugyuan64.telekin.data.PrefsStore
import com.bugyuan64.telekin.media.AudioPlayer
import com.bugyuan64.telekin.media.DeviceCodecSupportSummary
import com.bugyuan64.telekin.media.EncodedAu
import com.bugyuan64.telekin.media.LocalVideoCodecCap
import com.bugyuan64.telekin.media.MIME_VIDEO_AV1
import com.bugyuan64.telekin.media.MIME_VIDEO_AVC
import com.bugyuan64.telekin.media.MIME_VIDEO_HEVC
import com.bugyuan64.telekin.media.MicUplink
import com.bugyuan64.telekin.media.MobileNetworkKind
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.media.QualityProfileInput
import com.bugyuan64.telekin.media.QualitySemantics
import com.bugyuan64.telekin.media.QualityTier
import com.bugyuan64.telekin.media.StreamChromaPreference
import com.bugyuan64.telekin.media.StreamCodecPreference
import com.bugyuan64.telekin.media.StreamColorDepthPreference
import com.bugyuan64.telekin.media.SupportedCodecsSummary
import com.bugyuan64.telekin.media.VideoDecoderController
import com.bugyuan64.telekin.media.probeDisplaySupportsHdr10
import com.bugyuan64.telekin.media.probeHardwareVideoDecoders
import com.bugyuan64.telekin.media.summarizeSupportedCodecs
import com.bugyuan64.telekin.service.TelekinSessionService
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.telekin_core.FfiAgentReportSnapshot
import uniffi.telekin_core.FfiAgentTaskReport
import uniffi.telekin_core.FfiAudioOpus
import uniffi.telekin_core.FfiAudioProcessingMode
import uniffi.telekin_core.FfiBuiltinAgentRequest
import uniffi.telekin_core.FfiChromaSubsampling
import uniffi.telekin_core.FfiClipboardPayload
import uniffi.telekin_core.FfiColorDepth
import uniffi.telekin_core.FfiConsentState
import uniffi.telekin_core.FfiControlOwnershipState
import uniffi.telekin_core.FfiCursorAsset
import uniffi.telekin_core.FfiCursorShape
import uniffi.telekin_core.FfiCursorState
import uniffi.telekin_core.FfiException
import uniffi.telekin_core.FfiFileTransferSnapshot
import uniffi.telekin_core.FfiFileTransferStatus
import uniffi.telekin_core.FfiHostFeatureState
import uniffi.telekin_core.FfiHostSummary
import uniffi.telekin_core.FfiMouseButton
import uniffi.telekin_core.FfiPairingResult
import uniffi.telekin_core.FfiQualityTier
import uniffi.telekin_core.FfiSessionState
import uniffi.telekin_core.FfiSessionStats
import uniffi.telekin_core.FfiSignalingState
import uniffi.telekin_core.FfiStreamOptions
import uniffi.telekin_core.FfiVideoAu
import uniffi.telekin_core.FfiVideoCodec
import uniffi.telekin_core.FfiVideoCodecCap
import uniffi.telekin_core.FfiVideoConfig
import uniffi.telekin_core.TelekinClient
import uniffi.telekin_core.TelekinListener
import java.io.File
import java.util.Locale
import java.util.UUID
import java.util.concurrent.Executors

fun StreamCodecPreference.toFfi(): FfiVideoCodec = when (this) {
    StreamCodecPreference.H264 -> FfiVideoCodec.H264
    StreamCodecPreference.H265 -> FfiVideoCodec.H265
    StreamCodecPreference.AV1 -> FfiVideoCodec.AV1
}

fun FfiVideoCodec.toPref(): StreamCodecPreference = when (this) {
    FfiVideoCodec.H264 -> StreamCodecPreference.H264
    FfiVideoCodec.H265 -> StreamCodecPreference.H265
    FfiVideoCodec.AV1 -> StreamCodecPreference.AV1
}

/** 扫码配对结果：区分首次绑定与目标电脑已存在于本机绑定列表。 */
data class PairWithQrOutcome(
    val binding: BoundHostInfo,
    val alreadyBound: Boolean,
)

/**
 * 主机下发的真实光标位图：形状、位图像素尺寸与热点（物理像素）一并携带，
 * 仅在主机光标形状或外观变化时更新一次。
 */
data class RemoteCursorAsset(
    val shape: FfiCursorShape,
    val image: ImageBitmap,
    val widthPx: Int,
    val heightPx: Int,
    val hotspotXPx: Int,
    val hotspotYPx: Int,
)

private fun hostIdFromQrUri(qrUri: String): String? {
    val trimmed = qrUri.trim()
    val prefix = "telekin://pair?d="
    if (!trimmed.startsWith(prefix)) return null
    return runCatching {
        val encoded = trimmed.substring(prefix.length)
        val bytes = android.util.Base64.decode(
            encoded,
            android.util.Base64.URL_SAFE or android.util.Base64.NO_PADDING or android.util.Base64.NO_WRAP,
        )
        org.json.JSONObject(String(bytes, Charsets.UTF_8))
            .optString("hid")
            .takeIf { it.isNotBlank() }
    }.getOrNull()
}

fun FfiVideoCodec.toMimeType(): String = when (this) {
    FfiVideoCodec.H264 -> MIME_VIDEO_AVC
    FfiVideoCodec.H265 -> MIME_VIDEO_HEVC
    FfiVideoCodec.AV1 -> MIME_VIDEO_AV1
}

fun StreamChromaPreference.toFfi(): FfiChromaSubsampling = when (this) {
    StreamChromaPreference.YUV420 -> FfiChromaSubsampling.YUV420
    StreamChromaPreference.YUV444 -> FfiChromaSubsampling.YUV444
}

fun FfiChromaSubsampling.toPref(): StreamChromaPreference = when (this) {
    FfiChromaSubsampling.YUV420 -> StreamChromaPreference.YUV420
    FfiChromaSubsampling.YUV444 -> StreamChromaPreference.YUV444
}

fun StreamColorDepthPreference.toFfi(): FfiColorDepth = when (this) {
    StreamColorDepthPreference.BIT8 -> FfiColorDepth.BIT8
    StreamColorDepthPreference.BIT10_HDR10 -> FfiColorDepth.BIT10_HDR10
}

fun FfiColorDepth.toPref(): StreamColorDepthPreference = when (this) {
    FfiColorDepth.BIT8 -> StreamColorDepthPreference.BIT8
    FfiColorDepth.BIT10_HDR10 -> StreamColorDepthPreference.BIT10_HDR10
}

fun QualityTier.toFfi(): FfiQualityTier = when (this) {
    QualityTier.SMOOTH -> FfiQualityTier.SMOOTH
    QualityTier.HD -> FfiQualityTier.HD
    QualityTier.QHD -> FfiQualityTier.QHD
    QualityTier.NATIVE -> FfiQualityTier.NATIVE
}

fun FfiQualityTier.toPref(): QualityTier = when (this) {
    FfiQualityTier.SMOOTH -> QualityTier.SMOOTH
    FfiQualityTier.HD -> QualityTier.HD
    FfiQualityTier.QHD -> QualityTier.QHD
    FfiQualityTier.NATIVE -> QualityTier.NATIVE
}

/**
 * Android 控制端核心桥接：二维码配对（本机 Keystore 保存绑定）、设备签名连接、
 * 完整画质/编解码/帧率设置、媒体解码/音频回调、文件/剪贴板/隐私屏/SAS、Agent 交互与前台保活。
 */
class CoreBridge(context: Context) {
    private val appContext: Context = context.applicationContext

    val prefsStore: PrefsStore = PrefsStore(appContext)
    val pairingStore: PairingStore = PairingStore(appContext)

    private val bridgeScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val inputExecutor = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "TelekinInputDispatch").apply { isDaemon = true }
    }
    private val inputDispatcher: CoroutineDispatcher = inputExecutor.asCoroutineDispatcher()
    private val inputScope = CoroutineScope(SupervisorJob() + inputDispatcher)

    private val clientInitMutex = Mutex()
    private val localWarmUpMutex = Mutex()
    private val disconnectLock = Any()
    private var activeDisconnectJob: Job? = null
    @Volatile
    private var connectionEpoch: Long = 0L
    @Volatile
    private var disconnectRequested: Boolean = false
    private var pendingDisconnectClearBinding: Boolean = false
    private val pairingLock = Any()
    private var pairingEpoch: Long = 0L
    private var pairingInFlight: Boolean = false

    @Volatile
    private var clientRef: TelekinClient? = null

    @Volatile
    private var probedCodecCaps: List<LocalVideoCodecCap>? = null

    @Volatile
    private var displaySupportsHdr10: Boolean = false

    @Volatile
    private var lastActiveServiceState: Boolean = false

    @Volatile
    private var shutdownCalled = false

    private val decoderFallbackLock = Any()
    private val attemptedDecoderFallbackKeys = HashSet<String>()

    private val remoteCursorListenersLock = Any()
    private val remoteCursorListeners = LinkedHashMap<Long, (FfiCursorState) -> Unit>()
    private var nextRemoteCursorListenerToken = 0L

    /** 订阅主机下行光标位置/形态变化；返回可用于解除订阅的 token。 */
    fun addRemoteCursorListener(listener: (FfiCursorState) -> Unit): Long = synchronized(remoteCursorListenersLock) {
        nextRemoteCursorListenerToken += 1L
        val token = nextRemoteCursorListenerToken
        remoteCursorListeners[token] = listener
        token
    }

    fun removeRemoteCursorListener(token: Long) {
        synchronized(remoteCursorListenersLock) {
            remoteCursorListeners.remove(token)
        }
    }

    private val micLock = Any()
    @Volatile
    private var micUplink: MicUplink? = null
    @Volatile
    private var firstVideoArrivalMs: Long = 0L
    @Volatile
    private var firstAudioArrivalMs: Long = 0L
    @Volatile
    private var avBaselineLogged: Boolean = false

    private val _initializing = MutableStateFlow(true)
    val initializing: StateFlow<Boolean> = _initializing.asStateFlow()

    private val _identity = MutableStateFlow<ControllerIdentity?>(null)
    val identity: StateFlow<ControllerIdentity?> = _identity.asStateFlow()

    private val _bindings = MutableStateFlow<List<BoundHostInfo>>(emptyList())
    val bindings: StateFlow<List<BoundHostInfo>> = _bindings.asStateFlow()

    private val _activeBinding = MutableStateFlow<BoundHostInfo?>(null)
    val activeBinding: StateFlow<BoundHostInfo?> = _activeBinding.asStateFlow()

    private val _sessionState = MutableStateFlow(FfiSessionState.IDLE)
    val sessionState: StateFlow<FfiSessionState> = _sessionState.asStateFlow()

    private val _sessionHostId = MutableStateFlow<String?>(null)
    val sessionHostId: StateFlow<String?> = _sessionHostId.asStateFlow()

    private val _sessionDetail = MutableStateFlow<String?>(null)
    val sessionDetail: StateFlow<String?> = _sessionDetail.asStateFlow()

    /** 最近一次连接的阶段耗时摘要（认证/通道/首帧），用于诊断面板与日志定位加载耗时。 */
    private val _connectionTiming = MutableStateFlow<String?>(null)
    val connectionTiming: StateFlow<String?> = _connectionTiming.asStateFlow()
    private val connectTimingLock = Any()
    private var connectStartedAtMs: Long = 0L
    private val connectStages = LinkedHashMap<String, Long>()

    private val _hostInfo = MutableStateFlow<FfiHostSummary?>(null)
    val hostInfo: StateFlow<FfiHostSummary?> = _hostInfo.asStateFlow()

    private val _agentStartNotice = MutableStateFlow<String?>(null)
    val agentStartNotice: StateFlow<String?> = _agentStartNotice.asStateFlow()

    private val adaptiveLinkGovernor = AdaptiveLinkGovernor()
    private val lastAdaptiveApplyLock = Any()
    private val _stats = MutableStateFlow<FfiSessionStats?>(null)
    val stats: StateFlow<FfiSessionStats?> = _stats.asStateFlow()

    private val _remoteClipboard = MutableStateFlow("")
    val remoteClipboard: StateFlow<String> = _remoteClipboard.asStateFlow()

    private val _cursorHidden = MutableStateFlow(false)
    val cursorHidden: StateFlow<Boolean> = _cursorHidden.asStateFlow()

    private val _cursorShape = MutableStateFlow(FfiCursorShape.DEFAULT)
    val cursorShape: StateFlow<FfiCursorShape> = _cursorShape.asStateFlow()

    /** 主机真实光标位图；仅在形状或外观变化时更新，形状不匹配时由 UI 退回内置光标。 */
    private val _cursorAsset = MutableStateFlow<RemoteCursorAsset?>(null)
    val cursorAsset: StateFlow<RemoteCursorAsset?> = _cursorAsset.asStateFlow()

    /** 当前 Surface 是否已经渲染出至少一帧；画面出现前键鼠输入一律禁用。 */
    private val _frameReady = MutableStateFlow(false)
    val frameReady: StateFlow<Boolean> = _frameReady.asStateFlow()

    private val _renderedFps = MutableStateFlow(0)
    val renderedFps: StateFlow<Int> = _renderedFps.asStateFlow()

    private val _videoSize = MutableStateFlow(0 to 0)
    val videoSize: StateFlow<Pair<Int, Int>> = _videoSize.asStateFlow()

    private val _errorMessage = MutableStateFlow<String?>(null)
    val errorMessage: StateFlow<String?> = _errorMessage.asStateFlow()

    private val _consentState = MutableStateFlow<FfiConsentState?>(null)
    val consentState: StateFlow<FfiConsentState?> = _consentState.asStateFlow()

    private val _featureState = MutableStateFlow<FfiHostFeatureState?>(null)
    val featureState: StateFlow<FfiHostFeatureState?> = _featureState.asStateFlow()

    private val _fileTransfers = MutableStateFlow<List<FfiFileTransferSnapshot>>(emptyList())
    val fileTransfers: StateFlow<List<FfiFileTransferSnapshot>> = _fileTransfers.asStateFlow()

    private val _ownershipState = MutableStateFlow<FfiControlOwnershipState?>(null)
    val ownershipState: StateFlow<FfiControlOwnershipState?> = _ownershipState.asStateFlow()

    private val _agentTask = MutableStateFlow<FfiAgentTaskReport?>(null)
    val agentTask: StateFlow<FfiAgentTaskReport?> = _agentTask.asStateFlow()

    private val _agentRecentTasks = MutableStateFlow<List<FfiAgentTaskReport>>(emptyList())
    val agentRecentTasks: StateFlow<List<FfiAgentTaskReport>> = _agentRecentTasks.asStateFlow()

    private val _currentNetworkKind = MutableStateFlow(MobileNetworkKind.UNKNOWN)
    private val _deviceCodecSummary = MutableStateFlow<SupportedCodecsSummary?>(null)
    val deviceCodecSummary: StateFlow<SupportedCodecsSummary?> = _deviceCodecSummary.asStateFlow()

    private val _deviceCodecSupport = MutableStateFlow<DeviceCodecSupportSummary?>(null)

    private val _streamClampNotice = MutableStateFlow<String?>(null)
    val streamClampNotice: StateFlow<String?> = _streamClampNotice.asStateFlow()

    private val _muteHostAudio = MutableStateFlow(false)

    private val _currentStreamOptions = MutableStateFlow(buildStreamOptionsFromPrefs())
    val currentStreamOptions: StateFlow<FfiStreamOptions> = _currentStreamOptions.asStateFlow()

    val videoDecoder: VideoDecoderController = VideoDecoderController(
        onRequestKeyframe = { requestKeyframe() },
        onVideoSizeChanged = { width, height -> _videoSize.value = width to height },
        onRenderedFps = { fps ->
            _renderedFps.value = fps
            if (fps > 0 && _errorMessage.value?.startsWith("视频解码异常") == true) {
                _errorMessage.value = null
            }
        },
        onError = { message ->
            Log.w(TAG, "VideoDecoder 警告: $message")
            if (isSessionActive(_sessionState.value)) {
                _errorMessage.value = "视频解码异常：$message"
            }
        },
        onDecoderConfigFallback = { codecMime, hdr10, yuv444, reason ->
            handleDecoderConfigFallback(codecMime, hdr10, yuv444, reason)
        },
        onFrameAvailabilityChanged = { ready ->
            _frameReady.value = ready
            if (ready && isSessionActive(_sessionState.value)) recordConnectionStage("first_frame")
        },
    )

    val audioPlayer: AudioPlayer = AudioPlayer(
        initialMuted = !prefsStore.audioEnabled,
        initialVolume = 1.0f,
        initialVoiceAec = prefsStore.voiceAec,
    )

    init {
        observeNetworkKind()
    }

    private val nativeListener = object : TelekinListener {
        override fun onSignalingState(state: FfiSignalingState, detail: String?) = Unit

        override fun onSessionState(state: FfiSessionState, hostId: String?, detail: String?) {
            if (disconnectRequested) return
            _sessionState.value = state
            _sessionDetail.value = detail
            when (state) {
                FfiSessionState.AUTHENTICATING -> recordConnectionStage("auth")
                FfiSessionState.PENDING_CONSENT -> recordConnectionStage("consent")
                FfiSessionState.NEGOTIATING -> recordConnectionStage("negotiate")
                FfiSessionState.CONNECTED -> recordConnectionStage("connected")
                else -> Unit
            }
            if (!hostId.isNullOrBlank()) {
                _sessionHostId.value = hostId
                if (_activeBinding.value == null) {
                    _activeBinding.value = bindingFromHostId(hostId)
                }
            }
            when (state) {
                FfiSessionState.CONNECTED -> {
                    adaptiveLinkGovernor.reset()
                    audioPlayer.setMuted(!prefsStore.audioEnabled)
                    audioPlayer.setVoiceAec(prefsStore.voiceAec, appContext)
                    startMicUplinkIfReady()
                    bridgeScope.launch { runCatching { clientRef?.requestAgentSnapshot() } }
                }
                FfiSessionState.FAILED -> {
                    resetConnectionTiming(clearSummary = false)
                    stopMicUplink()
                    videoDecoder.resetForSession()
                    audioPlayer.resetSession()
                    audioPlayer.setVoiceAec(false, appContext)
                    _renderedFps.value = 0
                    _frameReady.value = false
                }
                FfiSessionState.IDLE, FfiSessionState.CLOSED -> {
                    resetSessionEphemeralState(clearHostId = false)
                }
                else -> Unit
            }
            syncSessionForegroundService(state)
        }

        private fun noteVideoArrival() {
            if (firstVideoArrivalMs == 0L) {
                firstVideoArrivalMs = SystemClock.elapsedRealtime()
                logAvBaselineIfReady()
            }
        }

        private fun noteAudioArrival() {
            if (firstAudioArrivalMs == 0L) {
                firstAudioArrivalMs = SystemClock.elapsedRealtime()
                logAvBaselineIfReady()
            }
        }

        private fun logAvBaselineIfReady() {
            if (!avBaselineLogged && firstVideoArrivalMs > 0L && firstAudioArrivalMs > 0L) {
                avBaselineLogged = true
                Log.i(
                    TAG,
                    "av_baseline first_video_delta_ms=${firstAudioArrivalMs - firstVideoArrivalMs}",
                )
            }
        }

        override fun onHostInfo(host: FfiHostSummary) {
            _hostInfo.value = host
        }

        override fun onConsentState(state: FfiConsentState) {
            _consentState.value = state
        }

        override fun onVideoConfig(config: FfiVideoConfig) {
            videoDecoder.onVideoConfig(
                codecMime = config.codec.toMimeType(),
                width = config.width.toInt(),
                height = config.height.toInt(),
                sps = config.sps,
                pps = config.pps,
                hdr10 = config.hdr10,
                yuv444 = config.yuv444,
            )
        }

        override fun onVideoAu(au: FfiVideoAu) {
            noteVideoArrival()
            videoDecoder.enqueueAu(
                EncodedAu(
                    data = au.data,
                    ptsUs = au.ptsUs.toLong(),
                    isKeyframe = au.keyframe,
                    codecMime = au.codec.toMimeType(),
                    width = au.width.toInt(),
                    height = au.height.toInt(),
                    receivedAtMs = SystemClock.elapsedRealtime(),
                ),
            )
        }

        override fun onAudioOpus(packet: FfiAudioOpus) {
            noteAudioArrival()
            audioPlayer.enqueueOpus(opusFrame = packet.data, ptsUs = packet.ptsUs.toLong())
        }

        override fun onCursor(cursor: FfiCursorState) {
            val listeners = synchronized(remoteCursorListenersLock) {
                remoteCursorListeners.values.toList()
            }
            listeners.forEach { listener ->
                runCatching { listener(cursor) }
                    .onFailure { Log.w(TAG, "远程光标回调失败", it) }
            }
            val hidden = !cursor.visible || cursor.shape == FfiCursorShape.HIDDEN
            if (_cursorHidden.value != hidden) {
                _cursorHidden.value = hidden
            }
            if (_cursorShape.value != cursor.shape) {
                _cursorShape.value = cursor.shape
            }
        }

        override fun onCursorAsset(asset: FfiCursorAsset) {
            if (asset.png.isEmpty()) return
            val bitmap = runCatching {
                BitmapFactory.decodeByteArray(asset.png, 0, asset.png.size)
            }.getOrNull() ?: return
            _cursorAsset.value = RemoteCursorAsset(
                shape = asset.shape,
                image = bitmap.asImageBitmap(),
                widthPx = asset.width.toInt().takeIf { it > 0 } ?: bitmap.width,
                heightPx = asset.height.toInt().takeIf { it > 0 } ?: bitmap.height,
                hotspotXPx = asset.hotspotX.toInt(),
                hotspotYPx = asset.hotspotY.toInt(),
            )
        }

        override fun onClipboard(payload: FfiClipboardPayload) {
            _remoteClipboard.value = payload.text
        }

        override fun onFeatureState(state: FfiHostFeatureState) {
            _featureState.value = state
        }

        override fun onFileTransfer(snapshot: FfiFileTransferSnapshot) {
            _fileTransfers.update { current ->
                val idx = current.indexOfFirst { it.transferId == snapshot.transferId }
                if (idx >= 0) {
                    current.toMutableList().apply { set(idx, snapshot) }
                } else {
                    listOf(snapshot) + current
                }
            }
        }

        override fun onControlOwnership(state: FfiControlOwnershipState) {
            _ownershipState.value = state
        }

        override fun onFeatureActionResult(ok: Boolean, feature: String, message: String) {
            android.util.Log.i("CoreBridge", "FeatureActionResult feature=$feature ok=$ok message=$message")
            if (feature == "builtin_agent") {
                _agentStartNotice.value = if (ok) null else message.ifBlank { "内置 Agent 启动失败" }
            }
            if (!ok) {
                val label = when (feature) {
                    "builtin_agent" -> "内置 Agent 启动失败"
                    "privacy_screen" -> "隐私屏设置失败"
                    "send_sas" -> "发送安全注意键失败"
                    "virtual_display" -> "虚拟显示器操作失败"
                    "gamepad" -> "手柄分配失败"
                    else -> "功能操作失败（$feature）"
                }
                _errorMessage.value = "$label：${message.ifBlank { "未知原因" }}"
            }
        }

        override fun onAgentTaskUpdate(report: FfiAgentTaskReport) {
            _agentTask.value = report
            if (report.status == "running" && report.source == "builtin_agent") {
                _agentStartNotice.value = null
            }
            // 运行中的进度更新已由 report 携带完整字段，不再每次请求全量快照；
            // 仅在进入终态时刷新一次 recentTasks 历史摘要列表。
            if (report.status != "running" && report.status != "idle") {
                bridgeScope.launch { runCatching { clientRef?.requestAgentSnapshot() } }
            }
        }

        override fun onAgentReportSnapshot(snapshot: FfiAgentReportSnapshot) {
            _ownershipState.value = snapshot.ownership
            _agentTask.value = snapshot.activeTask
            _agentRecentTasks.value = snapshot.recentTasks
        }

        override fun onStats(stats: FfiSessionStats) {
            _stats.value = stats
            // 仅在会话活跃时做链路自适应收敛；返回非空表示下发给主机的运行时串流参数需要调整。
            if (isSessionActive(_sessionState.value)) {
                val nowMs = android.os.SystemClock.elapsedRealtime()
                val adjusted = synchronized(lastAdaptiveApplyLock) {
                    adaptiveLinkGovernor.onTelemetry(
                        base = _currentStreamOptions.value,
                        measuredBitrateKbps = stats.bitrateKbps.toInt(),
                        packetsLost = stats.packetsLost,
                        icePath = stats.icePath,
                        nowMs = nowMs,
                    )
                }
                if (adjusted != null) {
                    android.util.Log.i(
                        "CoreBridge",
                        "Adaptive link adjustment: bitrate=${adjusted.bitrateKbps}kbps " +
                            "maxWidth=${adjusted.maxWidth} (path=${stats.icePath}, measured=${stats.bitrateKbps}kbps, lost=${stats.packetsLost})",
                    )
                    bridgeScope.launch {
                        runCatching { clientRef?.setStreamConfig(adjusted) }
                    }
                }
            }
        }

        override fun onError(code: String, message: String) {
            _errorMessage.value = formatFfiError(code, message)
        }
    }

    private fun beginConnectionTiming() {
        synchronized(connectTimingLock) {
            connectStartedAtMs = SystemClock.elapsedRealtime()
            connectStages.clear()
            _connectionTiming.value = null
        }
    }

    private fun resetConnectionTiming(clearSummary: Boolean) {
        synchronized(connectTimingLock) {
            connectStartedAtMs = 0L
            connectStages.clear()
            if (clearSummary) _connectionTiming.value = null
        }
    }

    private fun recordConnectionStage(stage: String) {
        val started = synchronized(connectTimingLock) {
            if (connectStartedAtMs <= 0L) return
            val elapsed = (SystemClock.elapsedRealtime() - connectStartedAtMs).coerceAtLeast(0L)
            connectStages[stage] = elapsed
            val summary = connectStages.entries.joinToString(" · ") { (key, value) ->
                val label = when (key) {
                    "connect" -> "发起"
                    "auth" -> "认证"
                    "consent" -> "确认"
                    "negotiate" -> "协商"
                    "connected" -> "通道"
                    "first_frame" -> "首帧"
                    else -> key
                }
                "$label ${value}ms"
            }
            _connectionTiming.value = summary
            summary
        }
        Log.i(TAG, "connect_timing $started")
    }

    fun restoreSession() {
        bridgeScope.launch {
            _initializing.value = true
            try {
                warmUpLocalState()
                val id = pairingStore.ensureIdentity(buildDeviceDisplayName())
                _identity.value = id
                _bindings.value = pairingStore.loadBindings()
                ensureClient()
            } catch (t: Throwable) {
                Log.w(TAG, "初始化本地配对状态失败", t)
                _errorMessage.value = formatThrowable(t, "初始化本地状态失败")
            } finally {
                _initializing.value = false
            }
        }
    }

    private suspend fun ensureClient(): TelekinClient {
        return clientInitMutex.withLock {
            clientRef?.let { return@withLock it }
            val caps = warmUpLocalState()
            val created = TelekinClient(nativeListener)
            try {
                created.configure(BuildConfig.DEFAULT_SIGNALING_WS_URL)
                val id = pairingStore.ensureIdentity(buildDeviceDisplayName())
                _identity.value = id
                created.setIdentity(
                    controllerId = id.controllerId,
                    controllerName = id.controllerName,
                    controllerPublicKey = id.publicKey,
                    controllerPrivateKey = id.privateKey,
                )
                created.reportCodecCaps(
                    caps.map { cap ->
                        FfiVideoCodecCap(
                            mimeType = cap.mimeType,
                            decoderName = cap.decoderName,
                            maxWidth = cap.maxWidth.coerceAtLeast(0).toUInt(),
                            maxHeight = cap.maxHeight.coerceAtLeast(0).toUInt(),
                            maxFps = cap.maxFps.coerceAtLeast(0).toUInt(),
                            maxFps1080p = cap.maxFps1080p.coerceAtLeast(0).toUInt(),
                            maxFps2k = cap.maxFps2k.coerceAtLeast(0).toUInt(),
                            maxFps4k = cap.maxFps4k.coerceAtLeast(0).toUInt(),
                            hardwareAccelerated = cap.hardwareAccelerated,
                            supportsLowLatency = cap.supportsLowLatency,
                            supports10bit = cap.supports10Bit && displaySupportsHdr10,
                        )
                    },
                )
            } catch (t: Throwable) {
                runCatching { created.shutdown() }
                throw t
            }
            clientRef = created
            created
        }
    }

    private fun applyIdentity(client: TelekinClient): ControllerIdentity {
        val id = pairingStore.ensureIdentity(buildDeviceDisplayName())
        _identity.value = id
        client.setIdentity(
            controllerId = id.controllerId,
            controllerName = id.controllerName,
            controllerPublicKey = id.publicKey,
            controllerPrivateKey = id.privateKey,
        )
        return id
    }

    private suspend fun warmUpLocalState(): List<LocalVideoCodecCap> = localWarmUpMutex.withLock {
        pairingStore.warmUp()
        refreshNetworkKind()
        val existing = probedCodecCaps
        if (existing != null) return@withLock existing
        val caps = probeHardwareVideoDecoders(includeSoftwareFallback = true)
        val hdr10Display = probeDisplaySupportsHdr10(appContext)
        displaySupportsHdr10 = hdr10Display
        val summary = summarizeSupportedCodecs(caps, displaySupportsHdr10 = hdr10Display)
        _deviceCodecSummary.value = summary
        _deviceCodecSupport.value = DeviceCodecSupportSummary(
            h264 = summary.supportsAvc,
            h265 = summary.supportsHevc,
            av1 = summary.supportsAv1,
            h265TenBit = summary.supports10BitForMime(MIME_VIDEO_HEVC),
            av1TenBit = summary.supports10BitForMime(MIME_VIDEO_AV1),
            displayHdr10 = hdr10Display,
            yuv444 = summary.supportsYuv444,
        )
        probedCodecCaps = caps
        if (!isSessionActive(_sessionState.value)) {
            _currentStreamOptions.value = buildStreamOptionsFromPrefs()
        }
        caps
    }

    /** 取消正在等待的扫码配对；返回配对页/离开页面时调用，阻止迟到结果写入绑定。 */
    fun cancelPairing() {
        synchronized(pairingLock) { pairingEpoch += 1 }
    }

    suspend fun pairWithQr(qrUri: String): Result<PairWithQrOutcome> = withContext(Dispatchers.IO) {
        _errorMessage.value = null
        val startedEpoch: Long
        synchronized(pairingLock) {
            if (pairingInFlight) {
                return@withContext Result.failure(RuntimeException("正在进行配对，请稍候"))
            }
            pairingInFlight = true
            startedEpoch = pairingEpoch
        }
        try {
            val existingByQr = hostIdFromQrUri(qrUri)?.let { hostId ->
                _bindings.value.firstOrNull { it.hostId == hostId }
                    ?: pairingStore.loadBindings().firstOrNull { it.hostId == hostId }
            }
            if (existingByQr != null) {
                // 本机已经绑定该电脑：不再向电脑端重复发起配对请求，直接提示已绑定。
                _bindings.value = pairingStore.loadBindings()
                return@withContext Result.success(PairWithQrOutcome(existingByQr, alreadyBound = true))
            }
            try {
                val client = ensureClient()
                applyIdentity(client)
                val result: FfiPairingResult = client.pairWithQr(qrUri)
                if (synchronized(pairingLock) { startedEpoch != pairingEpoch }) {
                    return@withContext Result.failure(RuntimeException("配对已取消"))
                }
                val binding = pairingStore.addBinding(result)
                _bindings.value = pairingStore.loadBindings()
                Result.success(PairWithQrOutcome(binding, alreadyBound = false))
            } catch (t: Throwable) {
                val msg = formatThrowable(t, "扫码配对失败")
                _errorMessage.value = msg
                Result.failure(RuntimeException(msg, t))
            }
        } finally {
            synchronized(pairingLock) { pairingInFlight = false }
        }
    }

    fun connectToBinding(binding: BoundHostInfo) {
        val opts = buildStreamOptionsFromPrefs()
        val epoch: Long
        val previousDisconnect: Job?
        synchronized(disconnectLock) {
            connectionEpoch += 1
            epoch = connectionEpoch
            previousDisconnect = activeDisconnectJob
            disconnectRequested = false
        }
        _currentStreamOptions.value = opts
        beginConnectionTiming()
        recordConnectionStage("connect")
        _activeBinding.value = binding
        _sessionHostId.value = binding.hostId
        _sessionDetail.value = null
        _errorMessage.value = null
        _hostInfo.value = null
        _ownershipState.value = null
        _agentTask.value = null
        _agentRecentTasks.value = emptyList()
        _sessionState.value = FfiSessionState.CONNECTING
        _frameReady.value = false
        firstVideoArrivalMs = 0L
        firstAudioArrivalMs = 0L
        avBaselineLogged = false
        videoDecoder.resetForSession()
        syncSessionForegroundService(FfiSessionState.CONNECTING)

        bridgeScope.launch {
            previousDisconnect?.join()
            if (epoch != connectionEpoch) return@launch
            try {
                val client = ensureClient()
                applyIdentity(client)
                audioPlayer.setMuted(!opts.audioEnabled)
                audioPlayer.setVoiceAec(prefsStore.voiceAec, appContext)
                client.connectBoundHost(
                    hostId = binding.hostId,
                    hostName = binding.hostName,
                    signalingUrl = binding.signalingUrl,
                    hostPublicKey = binding.hostPublicKey,
                    opts = opts,
                )
            } catch (t: Throwable) {
                if (epoch != connectionEpoch) return@launch
                val msg = formatThrowable(t, "发起连接失败")
                _sessionDetail.value = msg
                _errorMessage.value = msg
                _sessionState.value = FfiSessionState.FAILED
                syncSessionForegroundService(FfiSessionState.FAILED)
            }
        }
    }

    private fun bindingFromHostId(hostId: String): BoundHostInfo? =
        _bindings.value.firstOrNull { it.hostId == hostId } ?: _activeBinding.value

    fun retryLastConnection() {
        val binding = _activeBinding.value ?: return
        connectToBinding(binding)
    }

    fun leaveSession() {
        launchDisconnectJob(clearActiveBinding = true)
    }

    fun unbindBinding(binding: BoundHostInfo) {
        bridgeScope.launch {
            try {
                pairingStore.removeBinding(binding.hostId)
                _bindings.value = pairingStore.loadBindings()
                if (_activeBinding.value?.hostId == binding.hostId) {
                    _activeBinding.value = null
                }
                runCatching {
                    val client = ensureClient()
                    applyIdentity(client)
                    client.unbindRemote(binding.hostId, binding.signalingUrl)
                }
            } catch (t: Throwable) {
                Log.w(TAG, "解除绑定失败", t)
            }
        }
    }

    fun clearError() {
        _errorMessage.value = null
    }

    fun dismissStreamClampNotice() {
        _streamClampNotice.value = null
    }

    fun dismissStreamMigrationNotice() {
        prefsStore.dismissStreamMigrationNotice()
    }

    fun notifyNetworkChanged() {
        refreshNetworkKind()
        if (!isSessionActive(_sessionState.value)) return
        bridgeScope.launch {
            runCatching { clientRef?.notifyNetworkChanged() }
                .onFailure { Log.w(TAG, "notifyNetworkChanged 失败", it) }
        }
    }

    private fun applyStreamOptions(opts: FfiStreamOptions) {
        val (effective, notice) = enforceLocalCapabilities(opts)
        val previous = _currentStreamOptions.value
        _currentStreamOptions.value = effective
        if (previous.maxWidth != effective.maxWidth || previous.fps != effective.fps) {
            videoDecoder.onStreamProfileChanged()
        }
        if (!notice.isNullOrBlank()) {
            _streamClampNotice.value = notice
        }
        audioPlayer.setMuted(!effective.audioEnabled)
        audioPlayer.setVoiceAec(
            enabled = effective.audioProcessingMode == FfiAudioProcessingMode.VOICE_AEC,
            context = appContext,
        )
        if (isSessionActive(_sessionState.value)) {
            bridgeScope.launch {
                runCatching { clientRef?.setStreamConfig(effective) }
                    .onFailure { _errorMessage.value = formatThrowable(it, "更新串流设置失败") }
            }
        }
    }

    fun setSessionQualityTier(tier: QualityTier) {
        prefsStore.setQualityTier(tier)
        prefsStore.markStreamConfigCustomized(true)
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionFps(fps: Int) {
        val clamped = fps.coerceIn(QualityMath.FPS_MIN, QualityMath.HIGH_FPS_MAX)
        prefsStore.setStreamFps(clamped)
        prefsStore.markStreamConfigCustomized(true)
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionCustomBitrate(kbps: Int?) {
        prefsStore.setCustomBitrateKbps(kbps)
        prefsStore.markStreamConfigCustomized(true)
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionAllowHighFps(enabled: Boolean) {
        prefsStore.setAllowHighFps(enabled)
        if (!enabled && prefsStore.defaultFps > QualityMath.FPS_MAX) {
            prefsStore.setStreamFps(QualityMath.FPS_MAX)
        }
        prefsStore.markStreamConfigCustomized(true)
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionCustomMaxWidth(width: Int?) {
        prefsStore.setCustomMaxWidth(width)
        prefsStore.markStreamConfigCustomized(true)
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionCodec(codec: StreamCodecPreference) {
        prefsStore.defaultCodec = codec
        prefsStore.markStreamConfigCustomized(true)
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionChroma(chroma: StreamChromaPreference) {
        prefsStore.defaultChroma = chroma
        prefsStore.markStreamConfigCustomized(true)
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionColorDepth(colorDepth: StreamColorDepthPreference) {
        prefsStore.defaultColorDepth = colorDepth
        prefsStore.markStreamConfigCustomized(true)
        refreshStreamOptionsFromPrefs()
    }

    /** 开关实验性 10-bit HDR10；关闭时回退 SDR 并立即应用。 */
    fun setExperimentalHdr10Enabled(enabled: Boolean) {
        prefsStore.experimentalHdr10Enabled = enabled
        if (!enabled && prefsStore.defaultColorDepth == StreamColorDepthPreference.BIT10_HDR10) {
            prefsStore.defaultColorDepth = StreamColorDepthPreference.BIT8
        }
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionAudioEnabled(enabled: Boolean) {
        prefsStore.audioEnabled = enabled
        refreshStreamOptionsFromPrefs()
    }

    fun setSessionVoiceAec(enabled: Boolean) {
        prefsStore.voiceAec = enabled
        val updated = _currentStreamOptions.value.copy(
            audioProcessingMode = if (enabled) FfiAudioProcessingMode.VOICE_AEC else FfiAudioProcessingMode.RAW_STEREO,
        )
        applyStreamOptions(updated)
        if (micUplink != null) {
            stopMicUplink()
            startMicUplinkIfReady()
        }
    }

    fun hasMicPermission(): Boolean =
        ContextCompat.checkSelfPermission(appContext, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED

    /**
     * 开关麦克风上行：需要 RECORD_AUDIO 权限；会话活跃时立即启停 16kHz 单声道采集。
     * 返回是否已接受该设置（无权限时返回 false 并提示）。
     */
    fun setMicUplinkEnabled(enabled: Boolean): Boolean {
        if (enabled && !hasMicPermission()) {
            prefsStore.micUplinkEnabled = false
            _errorMessage.value = "需要麦克风权限才能开启麦克风上行"
            return false
        }
        prefsStore.micUplinkEnabled = enabled
        if (enabled) {
            startMicUplinkIfReady()
        } else {
            stopMicUplink()
        }
        if (isSessionActive(_sessionState.value)) {
            TelekinSessionService.refresh(appContext)
        }
        return true
    }

    private fun startMicUplinkIfReady() {
        if (!prefsStore.micUplinkEnabled || !hasMicPermission()) return
        if (!isSessionActive(_sessionState.value)) return
        val client = clientRef ?: return
        synchronized(micLock) {
            if (micUplink != null) return
            val uplink = MicUplink { data ->
                runCatching { client.sendMicFrame(data) }
                    .onFailure { Log.w(TAG, "发送麦克风上行帧失败", it) }
            }
            if (uplink.start(enableAec = true)) {
                micUplink = uplink
                audioPlayer.setVoiceAec(true, appContext)
            } else {
                prefsStore.micUplinkEnabled = false
                _errorMessage.value = "无法启动麦克风采集，请检查麦克风是否被占用"
            }
        }
    }

    private fun stopMicUplink() {
        val uplink = synchronized(micLock) {
            val current = micUplink
            micUplink = null
            current
        }
        uplink?.stop()
        if (uplink != null && isSessionActive(_sessionState.value)) {
            audioPlayer.setVoiceAec(prefsStore.voiceAec, appContext)
        }
    }

    fun setSessionMuteHostAudio(muted: Boolean) {
        _muteHostAudio.value = muted
        val updated = _currentStreamOptions.value.copy(muteHostAudio = muted)
        applyStreamOptions(updated)
    }

    fun resetStreamDefaults() {
        val defaultFps = QualityMath.defaultFpsForNetwork(_currentNetworkKind.value)
        prefsStore.setQualityTier(QualityTier.HD)
        prefsStore.setStreamFps(defaultFps)
        prefsStore.setCustomBitrateKbps(null)
        prefsStore.setCustomMaxWidth(null)
        prefsStore.setAllowHighFps(false)
        prefsStore.defaultCodec = StreamCodecPreference.H264
        prefsStore.defaultChroma = StreamChromaPreference.YUV420
        prefsStore.defaultColorDepth = StreamColorDepthPreference.BIT8
        prefsStore.markStreamConfigCustomized(false)
        refreshStreamOptionsFromPrefs()
    }

    private fun refreshStreamOptionsFromPrefs() {
        val next = buildStreamOptionsFromPrefs()
        _currentStreamOptions.value = next
        audioPlayer.setMuted(!next.audioEnabled)
        audioPlayer.setVoiceAec(
            enabled = next.audioProcessingMode == FfiAudioProcessingMode.VOICE_AEC,
            context = appContext,
        )
        if (isSessionActive(_sessionState.value)) {
            bridgeScope.launch {
                runCatching { clientRef?.setStreamConfig(next) }
                    .onFailure { _errorMessage.value = formatThrowable(it, "更新串流设置失败") }
            }
        }
    }

    private fun buildStreamOptionsFromPrefs(): FfiStreamOptions {
        val snap = prefsStore.state.value
        val tier = snap.qualityTier
        val requestedFps = snap.defaultFps.coerceIn(QualityMath.FPS_MIN, QualityMath.HIGH_FPS_MAX)
        val codecMime = snap.defaultCodec.toFfi().toMimeType()
        val summary = _deviceCodecSummary.value.takeIf { probedCodecCaps != null }
        val clamp = QualityMath.resolveEffectiveStreamClamp(
            tier = tier,
            requestedFps = requestedFps,
            customMaxWidth = snap.customMaxWidth,
            customBitrateKbps = snap.customBitrateKbps,
            codecMime = codecMime,
            summary = summary,
        )
        _streamClampNotice.value = clamp.clampNotice
        val raw = FfiStreamOptions(
            fps = clamp.effectiveFps.coerceIn(5, 120).toUInt(),
            bitrateKbps = clamp.effectiveBitrateKbps.coerceIn(300, 50_000).toUInt(),
            qualityTier = tier.toFfi(),
            maxWidth = clamp.effectiveWidth.takeIf { it > 0 }?.toUInt(),
            monitorIndex = null,
            audioEnabled = snap.audioEnabled,
            codec = snap.defaultCodec.toFfi(),
            chroma = snap.defaultChroma.toFfi(),
            colorDepth = if (snap.experimentalHdr10Enabled) {
                snap.defaultColorDepth.toFfi()
            } else {
                FfiColorDepth.BIT8
            },
            embedCursor = false,
            audioProcessingMode = if (snap.voiceAec) {
                FfiAudioProcessingMode.VOICE_AEC
            } else {
                FfiAudioProcessingMode.RAW_STEREO
            },
            muteHostAudio = _muteHostAudio.value,
        )
        return enforceLocalCapabilities(raw).first
    }

    private fun enforceLocalCapabilities(opts: FfiStreamOptions): Pair<FfiStreamOptions, String?> {
        val deviceSupport = if (probedCodecCaps != null) _deviceCodecSupport.value else null
        val customBitrate = prefsStore.state.value.customBitrateKbps
        val input = QualityProfileInput(
            codec = opts.codec.toPref(),
            chroma = opts.chroma.toPref(),
            colorDepth = if (prefsStore.state.value.experimentalHdr10Enabled) {
                opts.colorDepth.toPref()
            } else {
                StreamColorDepthPreference.BIT8
            },
            bitrateKbps = opts.bitrateKbps.toInt(),
            maxWidth = opts.maxWidth?.toInt() ?: 0,
            fps = opts.fps.toInt(),
        )
        val enforced = QualitySemantics.enforceSupportedOptions(input, deviceSupport)
        val summary = _deviceCodecSummary.value.takeIf { probedCodecCaps != null }
        val tier = opts.qualityTier?.toPref() ?: QualityTier.fromMaxWidth(input.maxWidth)
        val effectiveCodecFfi = enforced.effective.codec.toFfi()
        val clamped = QualityMath.resolveEffectiveStreamClamp(
            tier = tier,
            requestedFps = enforced.effective.fps,
            customMaxWidth = enforced.effective.maxWidth.takeIf { it > 0 },
            customBitrateKbps = customBitrate,
            codecMime = effectiveCodecFfi.toMimeType(),
            summary = summary,
        )
        _streamClampNotice.value = clamped.clampNotice
        val expectedBitrate = QualityMath.effectiveBitrateKbps(tier, clamped.effectiveFps, customBitrate)
            .coerceIn(300, 50_000)
        if (!enforced.downgraded &&
            clamped.effectiveFps == enforced.effective.fps &&
            clamped.effectiveWidth == enforced.effective.maxWidth &&
            expectedBitrate == opts.bitrateKbps.toInt()
        ) {
            return opts to null
        }
        val effective = opts.copy(
            codec = effectiveCodecFfi,
            chroma = enforced.effective.chroma.toFfi(),
            colorDepth = enforced.effective.colorDepth.toFfi(),
            bitrateKbps = expectedBitrate.toUInt(),
            maxWidth = clamped.effectiveWidth.takeIf { it > 0 }?.toUInt(),
            fps = clamped.effectiveFps.coerceIn(5, 120).toUInt(),
        )
        val reason = enforced.reasons.firstOrNull()
        val notice = if (reason != null) {
            "当前设备不支持所选规格，已自动调整：$reason"
        } else {
            clamped.clampNotice ?: "当前画质或帧率超出设备硬件解码上限，已自动限制"
        }
        Log.i(TAG, "Downgraded requested stream options: $opts -> $effective ($reason)")
        return effective to notice
    }

    private fun handleDecoderConfigFallback(
        codecMime: String,
        hdr10: Boolean,
        yuv444: Boolean,
        reason: String,
    ) {
        if (!isSessionActive(_sessionState.value)) return
        val fallbackKey = "$codecMime|$hdr10|$yuv444"
        val shouldAttempt = synchronized(decoderFallbackLock) {
            attemptedDecoderFallbackKeys.add(fallbackKey)
        }
        if (!shouldAttempt) return
        val cur = _currentStreamOptions.value
        val curInput = QualityProfileInput(
            codec = cur.codec.toPref(),
            chroma = if (yuv444) StreamChromaPreference.YUV444 else cur.chroma.toPref(),
            colorDepth = if (hdr10) StreamColorDepthPreference.BIT10_HDR10 else cur.colorDepth.toPref(),
            bitrateKbps = cur.bitrateKbps.toInt(),
            maxWidth = cur.maxWidth?.toInt() ?: 0,
            fps = cur.fps.toInt(),
        )
        val next = QualitySemantics.computeRuntimeDecoderFallback(curInput) ?: return
        val downgraded = cur.copy(
            codec = next.codec.toFfi(),
            chroma = next.chroma.toFfi(),
            colorDepth = next.colorDepth.toFfi(),
        )
        Log.w(TAG, "MediaCodec config failed ($reason); downgrading stream to $downgraded")
        _errorMessage.value =
            "设备硬件解码不支持当前规格（$codecMime${if (hdr10) " HDR10" else ""}${if (yuv444) " 4:4:4" else ""}），已自动降级至 ${next.codec.displayLabel} ${next.colorDepth.displayLabel}"
        applyStreamOptions(downgraded)
    }

    fun selectMonitor(index: UInt) {
        val updated = _currentStreamOptions.value.copy(monitorIndex = index)
        _currentStreamOptions.value = updated
        bridgeScope.launch {
            runCatching { clientRef?.selectMonitor(index) }
                .onFailure { _errorMessage.value = formatThrowable(it, "切换显示器失败") }
        }
    }

    fun requestKeyframe() {
        bridgeScope.launch { runCatching { clientRef?.requestKeyframe() } }
    }

    /** 加载首帧超时兜底：重建解码器并请求新的关键帧。 */
    fun recoverVideoPipeline() {
        if (!isSessionActive(_sessionState.value)) return
        videoDecoder.forceRecover()
        requestKeyframe()
    }

    fun setPrivacyScreen(enabled: Boolean) {
        bridgeScope.launch {
            runCatching { clientRef?.setPrivacyScreen(enabled) }
                .onFailure { _errorMessage.value = formatThrowable(it, "切换隐私黑屏失败") }
        }
    }

    fun sendSas() {
        bridgeScope.launch {
            runCatching { clientRef?.sendSas() }
                .onFailure { _errorMessage.value = formatThrowable(it, "发送 Ctrl+Alt+Del 失败") }
        }
    }

    fun sendClipboard(text: String) {
        bridgeScope.launch {
            runCatching { clientRef?.sendClipboardText(text) }
                .onFailure { _errorMessage.value = formatThrowable(it, "发送剪贴板失败") }
        }
    }

    fun sendFileFromUri(uri: Uri) {
        bridgeScope.launch {
            try {
                val client = ensureClient()
                val staged = stageContentUriToCache(uri)
                client.sendFile(staged.absolutePath)
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "发送文件失败")
            }
        }
    }

    fun cancelFileTransfer(id: String) {
        bridgeScope.launch {
            runCatching { clientRef?.cancelFileTransfer(id) }
                .onFailure { _errorMessage.value = formatThrowable(it, "取消文件传输失败") }
        }
    }

    fun requestHumanTakeover() {
        bridgeScope.launch {
            runCatching { clientRef?.requestHumanTakeover() }
                .onFailure { _errorMessage.value = formatThrowable(it, "请求人工接管失败") }
        }
    }

    fun setExternalAgentAllowed(allowed: Boolean) {
        bridgeScope.launch {
            runCatching { clientRef?.setExternalAgentAllowed(allowed) }
                .onFailure { _errorMessage.value = formatThrowable(it, "更新外部 Agent 权限失败") }
        }
    }

    fun startBuiltinAgent(
        goal: String,
        observeMode: String,
        maxSteps: Int,
        dryRun: Boolean,
        apiBaseUrl: String? = null,
        model: String? = null,
        apiKey: String? = null,
    ) {
        val cleanGoal = goal.trim()
        if (cleanGoal.isEmpty()) return
        _agentStartNotice.value = null
        val monitorIndex = _currentStreamOptions.value.monitorIndex ?: 0u
        bridgeScope.launch {
            try {
                val client = ensureClient()
                client.startBuiltinAgent(
                    FfiBuiltinAgentRequest(
                        goal = cleanGoal,
                        monitorIndex = monitorIndex,
                        observeMode = observeMode,
                        maxSteps = maxSteps.coerceIn(1, 50).toUInt(),
                        dryRun = dryRun,
                        apiBaseUrl = apiBaseUrl?.trim()?.takeIf { it.isNotEmpty() },
                        model = model?.trim()?.takeIf { it.isNotEmpty() },
                        apiKey = apiKey?.trim()?.takeIf { it.isNotEmpty() },
                    ),
                )
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "启动内置 Agent 失败")
            }
        }
    }

    fun cancelBuiltinAgent(taskId: String? = null) {
        bridgeScope.launch {
            runCatching { clientRef?.cancelBuiltinAgent(taskId) }
                .onFailure { _errorMessage.value = formatThrowable(it, "取消内置 Agent 失败") }
        }
    }

    fun sendPointerMove(x: Double, y: Double) {
        if (!_frameReady.value) return
        val client = clientRef ?: return
        inputScope.launch {
            runCatching { client.sendPointerMove(x.coerceIn(0.0, 1.0), y.coerceIn(0.0, 1.0)) }
        }
    }

    fun sendMouseButton(
        button: FfiMouseButton,
        pressed: Boolean,
        x: Double? = null,
        y: Double? = null,
    ) {
        if (pressed && !_frameReady.value) {
            Log.w(TAG, "首帧未就绪，丢弃鼠标按键按下: $button")
            return
        }
        val client = clientRef ?: return
        inputScope.launch {
            runCatching {
                client.sendMouseButton(
                    button = button,
                    pressed = pressed,
                    x = x?.coerceIn(0.0, 1.0),
                    y = y?.coerceIn(0.0, 1.0),
                )
            }.onFailure {
                Log.w(TAG, "发送鼠标按键失败: $button pressed=$pressed", it)
            }
        }
    }

    fun sendMouseWheel(deltaX: Double, deltaY: Double) {
        if (!_frameReady.value) return
        val client = clientRef ?: return
        inputScope.launch { runCatching { client.sendMouseWheel(deltaX, deltaY) } }
    }

    fun sendKey(code: String, pressed: Boolean) {
        if (pressed && !_frameReady.value) return
        val client = clientRef ?: return
        if (code.isBlank()) return
        inputScope.launch { runCatching { client.sendKey(code, pressed) } }
    }

    fun sendText(text: String) {
        if (!_frameReady.value) return
        val client = clientRef ?: return
        if (text.isEmpty()) return
        inputScope.launch { runCatching { client.sendText(text) } }
    }

    fun releaseAllKeys() {
        val client = clientRef ?: return
        inputScope.launch { runCatching { client.releaseAllKeys() } }
    }

    private fun launchDisconnectJob(clearActiveBinding: Boolean = false): Job {
        var jobToStart: Job? = null
        val job = synchronized(disconnectLock) {
            activeDisconnectJob?.takeIf { it.isActive }?.let {
                if (clearActiveBinding) {
                    pendingDisconnectClearBinding = true
                }
                return it
            }
            connectionEpoch += 1
            val jobEpoch = connectionEpoch
            disconnectRequested = true
            pendingDisconnectClearBinding = clearActiveBinding
            val created = bridgeScope.launch {
                try {
                    clientRef?.releaseAllKeys()
                    clientRef?.disconnect()
                } catch (t: Throwable) {
                    Log.w(TAG, "断开连接失败", t)
                } finally {
                    val self = coroutineContext[Job]
                    val apply: Boolean
                    val shouldClearBinding: Boolean
                    synchronized(disconnectLock) {
                        shouldClearBinding = pendingDisconnectClearBinding
                        pendingDisconnectClearBinding = false
                        if (activeDisconnectJob === self) {
                            activeDisconnectJob = null
                        }
                        apply = jobEpoch == connectionEpoch
                        if (apply) {
                            disconnectRequested = false
                        }
                    }
                    if (apply) {
                        _sessionState.value = FfiSessionState.IDLE
                        resetSessionEphemeralState(clearHostId = true)
                        if (shouldClearBinding) {
                            _activeBinding.value = null
                        }
                        syncSessionForegroundService(FfiSessionState.IDLE)
                    }
                }
            }
            activeDisconnectJob = created
            jobToStart = created
            created
        }
        jobToStart?.start()
        return job
    }

    fun disconnect() {
        launchDisconnectJob(clearActiveBinding = false)
    }

    suspend fun disconnectAndAwait(timeoutMs: Long = 2_500L) {
        val job = launchDisconnectJob(clearActiveBinding = false)
        val completed = withTimeoutOrNull(timeoutMs.coerceAtLeast(100L)) {
            job.join()
            true
        }
        if (completed == null) {
            Log.w(TAG, "disconnectAndAwait 超时，重置本地状态")
            _sessionState.value = FfiSessionState.IDLE
            resetSessionEphemeralState(clearHostId = true)
            syncSessionForegroundService(FfiSessionState.IDLE)
        }
    }

    fun onForegroundServiceTimeout(reason: String) {
        val detail = reason.trim().ifEmpty { appContext.getString(com.bugyuan64.telekin.R.string.service_timeout_detail) }
        Log.w(TAG, "前台服务超时: $detail")
        lastActiveServiceState = false
        _errorMessage.value = detail
        _sessionDetail.value = detail
        if (isSessionActive(_sessionState.value)) {
            bridgeScope.launch {
                try {
                    clientRef?.releaseAllKeys()
                    clientRef?.disconnect()
                } catch (t: Throwable) {
                    Log.w(TAG, "前台服务超时断开失败", t)
                } finally {
                    _sessionState.value = FfiSessionState.IDLE
                    resetSessionEphemeralState(clearHostId = true)
                    _sessionDetail.value = detail
                    _errorMessage.value = detail
                    lastActiveServiceState = false
                }
            }
        }
    }

    fun onForegroundServiceStartFailed(cause: Throwable) {
        Log.e(TAG, "启动会话前台服务失败", cause)
        lastActiveServiceState = false
        _errorMessage.value = "无法启动后台会话保活服务（${cause.message ?: "未知错误"}），切到后台后连接可能会中断"
    }

    fun shutdown() {
        if (shutdownCalled) return
        shutdownCalled = true
        stopMicUplink()
        syncSessionForegroundService(FfiSessionState.IDLE)
        runCatching { videoDecoder.release() }
        runCatching { audioPlayer.release() }
        runCatching { clientRef?.shutdown() }
        clientRef = null
        inputScope.cancel()
        inputExecutor.shutdown()
        bridgeScope.cancel()
    }

    private fun resetSessionEphemeralState(clearHostId: Boolean) {
        resetConnectionTiming(clearSummary = true)
        synchronized(decoderFallbackLock) {
            attemptedDecoderFallbackKeys.clear()
        }
        if (clearHostId) {
            _sessionHostId.value = null
            _hostInfo.value = null
        }
        _sessionDetail.value = null
        _consentState.value = null
        _featureState.value = null
        _fileTransfers.value = emptyList()
        _ownershipState.value = null
        _agentTask.value = null
        _agentRecentTasks.value = emptyList()
        adaptiveLinkGovernor.reset()
        _stats.value = null
        _renderedFps.value = 0
        _videoSize.value = 0 to 0
        _cursorHidden.value = false
        _cursorShape.value = FfiCursorShape.DEFAULT
        _cursorAsset.value = null
        _frameReady.value = false
        stopMicUplink()
        _remoteClipboard.value = ""
        firstVideoArrivalMs = 0L
        firstAudioArrivalMs = 0L
        avBaselineLogged = false
        videoDecoder.resetForSession()
        audioPlayer.resetSession()
        audioPlayer.setVoiceAec(false, appContext)
    }

    private fun syncSessionForegroundService(state: FfiSessionState) {
        val shouldRun = isSessionActive(state)
        if (shouldRun == lastActiveServiceState) return
        lastActiveServiceState = shouldRun
        if (shouldRun) {
            if (!TelekinSessionService.start(appContext) { cause -> onForegroundServiceStartFailed(cause) }) {
                lastActiveServiceState = false
            }
        } else {
            TelekinSessionService.stop(appContext)
        }
    }

    private fun stageContentUriToCache(uri: Uri): File {
        val resolver = appContext.contentResolver
        val resolvedName = queryDisplayName(uri)
            ?.replace(Regex("[\\\\/:*?\"<>|]"), "_")
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: "upload_${System.currentTimeMillis()}.bin"
        val rootDir = File(appContext.cacheDir, OUTGOING_TRANSFER_CACHE_DIR).apply { mkdirs() }
        pruneOldTransferCache(rootDir)
        val batchDir = File(rootDir, UUID.randomUUID().toString()).apply { mkdirs() }
        val targetFile = File(batchDir, resolvedName)
        resolver.openInputStream(uri)?.use { input ->
            targetFile.outputStream().use { output ->
                input.copyTo(output, bufferSize = 64 * 1024)
            }
        } ?: throw IllegalStateException("无法读取所选文件")
        return targetFile
    }

    private fun queryDisplayName(uri: Uri): String? {
        return try {
            appContext.contentResolver.query(
                uri,
                arrayOf(OpenableColumns.DISPLAY_NAME),
                null,
                null,
                null,
            )?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val colIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (colIdx >= 0) cursor.getString(colIdx) else null
                } else {
                    null
                }
            }
        } catch (_: Throwable) {
            null
        }
    }

    private fun pruneOldTransferCache(rootDir: File) {
        val activeIds = _fileTransfers.value.filter {
            it.status == FfiFileTransferStatus.OFFERING ||
                it.status == FfiFileTransferStatus.TRANSFERRING ||
                it.status == FfiFileTransferStatus.PAUSED
        }
        if (activeIds.isNotEmpty()) return
        val cutoff = System.currentTimeMillis() - TRANSFER_CACHE_TTL_MS
        rootDir.listFiles()?.forEach { child ->
            if (child.lastModified() < cutoff) {
                child.deleteRecursively()
            }
        }
    }

    private fun observeNetworkKind() {
        val kind = detectNetworkKind()
        _currentNetworkKind.value = kind
        // 只在无活跃会话时按网络类型套用默认 FPS；活跃会话中切换网络不自动改流配置，
        // 避免触发主机重建编码器造成帧率骤降。
        if (!isSessionActive(_sessionState.value)) {
            prefsStore.applyNetworkDefaultFpsIfUncustomized(kind)
        }
        val cm = runCatching { appContext.getSystemService(ConnectivityManager::class.java) }.getOrNull() ?: return
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) = refreshNetworkKind()
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) = refreshNetworkKind()
            override fun onLost(network: Network) = refreshNetworkKind()
        }
        runCatching { cm.registerDefaultNetworkCallback(callback) }
    }

    private fun refreshNetworkKind() {
        val kind = detectNetworkKind()
        val previous = _currentNetworkKind.value
        _currentNetworkKind.value = kind
        if (previous != kind && !isSessionActive(_sessionState.value)) {
            prefsStore.applyNetworkDefaultFpsIfUncustomized(kind)
        }
    }

    private fun detectNetworkKind(): MobileNetworkKind = runCatching {
        val cm = appContext.getSystemService(ConnectivityManager::class.java) ?: return@runCatching MobileNetworkKind.UNKNOWN
        val network = cm.activeNetwork ?: return@runCatching MobileNetworkKind.UNKNOWN
        val caps = cm.getNetworkCapabilities(network) ?: return@runCatching MobileNetworkKind.UNKNOWN
        when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> MobileNetworkKind.WIFI
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> MobileNetworkKind.CELLULAR
            else -> MobileNetworkKind.UNKNOWN
        }
    }.getOrDefault(MobileNetworkKind.UNKNOWN)

    companion object {
        private const val TAG = "CoreBridge"
        private const val OUTGOING_TRANSFER_CACHE_DIR = "outgoing_transfers"
        private const val TRANSFER_CACHE_TTL_MS = 30 * 60 * 1000L

        fun isSessionActive(state: FfiSessionState): Boolean = when (state) {
            FfiSessionState.CONNECTING,
            FfiSessionState.AUTHENTICATING,
            FfiSessionState.PENDING_CONSENT,
            FfiSessionState.NEGOTIATING,
            FfiSessionState.CONNECTED -> true
            else -> false
        }

        private fun buildDeviceDisplayName(): String {
            val manufacturer = Build.MANUFACTURER.orEmpty().trim()
            val model = Build.MODEL.orEmpty().trim()
            if (model.isEmpty()) return manufacturer.ifEmpty { "Android 手机" }
            if (manufacturer.isEmpty()) return model
            return if (model.lowercase(Locale.ROOT).startsWith(manufacturer.lowercase(Locale.ROOT))) {
                model
            } else {
                "$manufacturer $model"
            }
        }

        private fun formatThrowable(t: Throwable, fallback: String): String = when (t) {
            is FfiException.Failed -> formatFfiError(t.code, t.detail)
            else -> t.message?.takeIf { it.isNotBlank() } ?: fallback
        }

        private fun formatFfiError(code: String, detail: String): String {
            val cleanDetail = detail.trim()
            return if (cleanDetail.isNotEmpty()) cleanDetail else code
        }
    }
}
