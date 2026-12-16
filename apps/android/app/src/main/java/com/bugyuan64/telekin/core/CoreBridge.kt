package com.bugyuan64.telekin.core

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.OpenableColumns
import android.util.Log
import com.bugyuan64.telekin.BuildConfig
import com.bugyuan64.telekin.R
import com.bugyuan64.telekin.data.PrefsStore
import com.bugyuan64.telekin.data.SignalingUrlValidator
import com.bugyuan64.telekin.data.TokenStore
import com.bugyuan64.telekin.input.MacroCallbacks
import com.bugyuan64.telekin.input.MacroEngine
import com.bugyuan64.telekin.input.NamedRemoteShortcut
import com.bugyuan64.telekin.input.NamedShortcutKind
import com.bugyuan64.telekin.media.AudioPlayer
import com.bugyuan64.telekin.media.DeviceCodecSupportSummary
import com.bugyuan64.telekin.media.EncodedAu
import com.bugyuan64.telekin.media.LocalVideoCodecCap
import com.bugyuan64.telekin.media.MIME_VIDEO_AV1
import com.bugyuan64.telekin.media.MIME_VIDEO_AVC
import com.bugyuan64.telekin.media.MIME_VIDEO_HEVC
import com.bugyuan64.telekin.media.MobileNetworkKind
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.media.QualityProfileInput
import com.bugyuan64.telekin.media.QualityTier
import com.bugyuan64.telekin.media.QualitySemantics
import com.bugyuan64.telekin.media.StreamChromaPreference
import com.bugyuan64.telekin.media.StreamCodecPreference
import com.bugyuan64.telekin.media.StreamColorDepthPreference
import com.bugyuan64.telekin.media.SupportedCodecsSummary
import com.bugyuan64.telekin.media.VideoDecoderController
import com.bugyuan64.telekin.media.probeDisplaySupportsHdr10
import com.bugyuan64.telekin.media.probeHardwareVideoDecoders
import com.bugyuan64.telekin.media.summarizeSupportedCodecs
import com.bugyuan64.telekin.service.TelekinSessionService
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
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
import uniffi.telekin_core.FfiAudioOpus
import uniffi.telekin_core.FfiAudioProcessingMode
import uniffi.telekin_core.FfiAuthSession
import uniffi.telekin_core.FfiChromaSubsampling
import uniffi.telekin_core.FfiClipboardPayload
import uniffi.telekin_core.FfiColorDepth
import uniffi.telekin_core.FfiConsentState
import uniffi.telekin_core.FfiCursorShape
import uniffi.telekin_core.FfiCursorState
import uniffi.telekin_core.FfiEmailCodeResult
import uniffi.telekin_core.FfiException
import uniffi.telekin_core.FfiFileTransferSnapshot
import uniffi.telekin_core.FfiFileTransferStatus
import uniffi.telekin_core.FfiHostFeatureState
import uniffi.telekin_core.FfiHostSummary
import uniffi.telekin_core.FfiMouseButton
import uniffi.telekin_core.FfiSessionState
import uniffi.telekin_core.FfiSessionStats
import uniffi.telekin_core.FfiSignalingState
import uniffi.telekin_core.FfiQualityTier
import uniffi.telekin_core.FfiStreamOptions
import uniffi.telekin_core.FfiUserProfile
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
import java.util.concurrent.atomic.AtomicBoolean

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
 * Pure JVM-testable decision result for switching the signaling server URL.
 */
data class SignalingServerSwitchPlan(
    val valid: Boolean,
    val normalizedUrl: String? = null,
    val serverChanged: Boolean = false,
    val mustClearCredentialsAndForceRelogin: Boolean = false,
    val error: String? = null,
)

/**
 * Pure JVM-testable policy evaluating server URL changes to guarantee credentials and in-memory
 * sessions are always invalidated when pointing the client at a different server.
 */
object SignalingServerSwitchPolicy {
    fun evaluate(
        previousRawUrl: String,
        requestedRawUrl: String,
        allowCleartextLocalDev: Boolean,
    ): SignalingServerSwitchPlan {
        val validation = SignalingUrlValidator.validate(
            raw = requestedRawUrl,
            allowCleartextLocalDev = allowCleartextLocalDev,
        )
        val normalizedNewUrl = validation.normalizedUrl
        if (!validation.valid || normalizedNewUrl == null) {
            return SignalingServerSwitchPlan(
                valid = false,
                error = validation.error,
            )
        }
        val previousNormalized = SignalingUrlValidator.validate(
            raw = previousRawUrl,
            allowCleartextLocalDev = allowCleartextLocalDev,
        ).normalizedUrl ?: previousRawUrl.trim()
        val serverChanged = normalizedNewUrl != previousNormalized
        return SignalingServerSwitchPlan(
            valid = true,
            normalizedUrl = normalizedNewUrl,
            serverChanged = serverChanged,
            mustClearCredentialsAndForceRelogin = serverChanged,
        )
    }
}

/**
 * Application-wide thread-safe bridge between Kotlin/Compose UI, Android media pipelines,
 * and the Rust `telekin-core` UniFFI client.
 *
 * Hot-path media callbacks ([TelekinListener.onVideoConfig], [TelekinListener.onVideoAu],
 * [TelekinListener.onAudioOpus]) feed directly into [VideoDecoderController] and [AudioPlayer]
 * without allocating Compose state. All blocking FFI calls run off the UI thread.
 */
class CoreBridge(context: Context) {

    private val appContext: Context = context.applicationContext

    val tokenStore: TokenStore = TokenStore(appContext)
    val prefsStore: PrefsStore = PrefsStore(appContext)

    private val bridgeScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    // Dedicated single-threaded FIFO executor for input events so pointer moves, clicks,
    // scrolls, and key events never block the UI thread and strictly preserve ordering.
    private val inputExecutor = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "TelekinInputDispatch").apply { isDaemon = true }
    }
    private val inputDispatcher = inputExecutor.asCoroutineDispatcher()
    private val inputScope = CoroutineScope(SupervisorJob() + inputDispatcher)

    private val clientInitMutex = Mutex()
    private val localWarmUpMutex = Mutex()
    private val shutdownCalled = AtomicBoolean(false)

    private val macroLock = Any()
    private var activeMacroJob: Job? = null

    private val disconnectLock = Any()
    private var activeDisconnectJob: Job? = null

    @Volatile
    private var clientRef: TelekinClient? = null

    @Volatile
    private var probedCodecCaps: List<LocalVideoCodecCap>? = null

    @Volatile
    private var displaySupportsHdr10: Boolean = false

    private val decoderFallbackLock = Any()
    private val attemptedDecoderFallbackKeys = HashSet<String>()

    @Volatile
    private var lastActiveServiceState: Boolean = false

    @Volatile
    private var lastConnectHostId: String? = null

    /**
     * Optional low-overhead direct callback for remote cursor updates so the session stage
     * can synchronize virtual cursor state without driving extra Compose recompositions.
     */
    @Volatile
    var onRemoteCursorCallback: ((FfiCursorState) -> Unit)? = null

    private val _initializing = MutableStateFlow(true)
    val initializing: StateFlow<Boolean> = _initializing.asStateFlow()

    private val _cachedEmail = MutableStateFlow("")
    val cachedEmail: StateFlow<String> = _cachedEmail.asStateFlow()

    private val _deviceIdDisplay = MutableStateFlow("")
    val deviceIdDisplay: StateFlow<String> = _deviceIdDisplay.asStateFlow()

    private val _secureStorageAvailable = MutableStateFlow(true)
    val secureStorageAvailable: StateFlow<Boolean> = _secureStorageAvailable.asStateFlow()

    private val _deviceCodecSummary = MutableStateFlow(summarizeSupportedCodecs(emptyList()))
    val deviceCodecSummary: StateFlow<SupportedCodecsSummary> = _deviceCodecSummary.asStateFlow()

    private val _streamClampNotice = MutableStateFlow<String?>(null)
    val streamClampNotice: StateFlow<String?> = _streamClampNotice.asStateFlow()

    private val _currentNetworkKind = MutableStateFlow(MobileNetworkKind.UNKNOWN)
    val currentNetworkKind: StateFlow<MobileNetworkKind> = _currentNetworkKind.asStateFlow()

    private var networkCallback: ConnectivityManager.NetworkCallback? = null

    private val _deviceCodecSupport = MutableStateFlow(DeviceCodecSupportSummary())
    val deviceCodecSupport: StateFlow<DeviceCodecSupportSummary> = _deviceCodecSupport.asStateFlow()

    private val _runningMacroName = MutableStateFlow<String?>(null)
    val runningMacroName: StateFlow<String?> = _runningMacroName.asStateFlow()

    private val _cursorHidden = MutableStateFlow(false)
    val cursorHidden: StateFlow<Boolean> = _cursorHidden.asStateFlow()

    private val _signalingState = MutableStateFlow(FfiSignalingState.DISCONNECTED)
    val signalingState: StateFlow<FfiSignalingState> = _signalingState.asStateFlow()

    private val _signalingDetail = MutableStateFlow<String?>(null)
    val signalingDetail: StateFlow<String?> = _signalingDetail.asStateFlow()

    private val _user = MutableStateFlow<FfiUserProfile?>(null)
    val user: StateFlow<FfiUserProfile?> = _user.asStateFlow()

    private val _hosts = MutableStateFlow<List<FfiHostSummary>>(emptyList())
    val hosts: StateFlow<List<FfiHostSummary>> = _hosts.asStateFlow()

    private val _activeHostId = MutableStateFlow<String?>(null)
    val activeHostId: StateFlow<String?> = _activeHostId.asStateFlow()

    private val _sessionState = MutableStateFlow(FfiSessionState.IDLE)
    val sessionState: StateFlow<FfiSessionState> = _sessionState.asStateFlow()

    private val _sessionHostId = MutableStateFlow<String?>(null)
    val sessionHostId: StateFlow<String?> = _sessionHostId.asStateFlow()

    private val _sessionDetail = MutableStateFlow<String?>(null)
    val sessionDetail: StateFlow<String?> = _sessionDetail.asStateFlow()

    private val _consentState = MutableStateFlow<FfiConsentState?>(null)
    val consentState: StateFlow<FfiConsentState?> = _consentState.asStateFlow()

    private val _featureState = MutableStateFlow<FfiHostFeatureState?>(null)
    val featureState: StateFlow<FfiHostFeatureState?> = _featureState.asStateFlow()

    private val _stats = MutableStateFlow<FfiSessionStats?>(null)
    val stats: StateFlow<FfiSessionStats?> = _stats.asStateFlow()

    private val _renderedFps = MutableStateFlow(0)
    val renderedFps: StateFlow<Int> = _renderedFps.asStateFlow()

    private val _videoSize = MutableStateFlow(0 to 0)
    val videoSize: StateFlow<Pair<Int, Int>> = _videoSize.asStateFlow()

    private val _cursorState = MutableStateFlow(
        FfiCursorState(
            x = 0.5,
            y = 0.5,
            shape = FfiCursorShape.DEFAULT,
            visible = true,
        ),
    )
    val cursorState: StateFlow<FfiCursorState> = _cursorState.asStateFlow()

    private val _remoteClipboard = MutableStateFlow("")
    val remoteClipboard: StateFlow<String> = _remoteClipboard.asStateFlow()

    private val _fileTransfers = MutableStateFlow<List<FfiFileTransferSnapshot>>(emptyList())
    val fileTransfers: StateFlow<List<FfiFileTransferSnapshot>> = _fileTransfers.asStateFlow()

    private val _errorMessage = MutableStateFlow<String?>(null)
    val errorMessage: StateFlow<String?> = _errorMessage.asStateFlow()

    private val _authBusy = MutableStateFlow(false)
    val authBusy: StateFlow<Boolean> = _authBusy.asStateFlow()

    private val _currentStreamOptions = MutableStateFlow(buildStreamOptionsFromPrefs())
    val currentStreamOptions: StateFlow<FfiStreamOptions> = _currentStreamOptions.asStateFlow()

    val videoDecoder: VideoDecoderController = VideoDecoderController(
        onRequestKeyframe = { requestKeyframe() },
        onVideoSizeChanged = { width, height ->
            _videoSize.value = width to height
        },
        onRenderedFps = { fps ->
            _renderedFps.value = fps
        },
        onError = { message ->
            Log.w(TAG, "VideoDecoder warning: $message")
        },
        onDecoderConfigFallback = { codecMime, hdr10, yuv444, reason ->
            handleDecoderConfigFallback(codecMime, hdr10, yuv444, reason)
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
        override fun onSignalingState(state: FfiSignalingState, detail: String?) {
            _signalingState.value = state
            _signalingDetail.value = detail
        }

        override fun onAuth(user: FfiUserProfile?, hosts: List<FfiHostSummary>, error: String?) {
            _user.value = user
            if (user != null) {
                _hosts.value = hosts
            } else {
                _hosts.value = emptyList()
                _activeHostId.value = null
            }
            if (!error.isNullOrBlank()) {
                _errorMessage.value = error
            }
        }

        override fun onHostsUpdated(hosts: List<FfiHostSummary>, activeHostId: String?) {
            _hosts.value = hosts
            _activeHostId.value = activeHostId
        }

        override fun onSessionState(state: FfiSessionState, hostId: String?, detail: String?) {
            _sessionState.value = state
            _sessionDetail.value = detail
            if (hostId != null) {
                _sessionHostId.value = hostId
                lastConnectHostId = hostId
            }

            when (state) {
                FfiSessionState.CONNECTED -> {
                    val connectedHost = hostId ?: _sessionHostId.value
                    if (!connectedHost.isNullOrBlank()) {
                        prefsStore.recordRecentHost(connectedHost)
                    }
                    audioPlayer.setMuted(!prefsStore.audioEnabled)
                    if (prefsStore.voiceAec) {
                        audioPlayer.setVoiceAec(true, appContext)
                    }
                }

                FfiSessionState.IDLE,
                FfiSessionState.CLOSED -> {
                    resetSessionEphemeralState(clearHostId = true)
                }

                FfiSessionState.FAILED -> {
                    stopRunningMacro()
                    videoDecoder.auQueue.clear()
                    audioPlayer.setVoiceAec(false, appContext)
                    _renderedFps.value = 0
                }

                else -> Unit
            }

            syncSessionForegroundService(state)
        }

        override fun onConsentState(state: FfiConsentState) {
            _consentState.value = state
        }

        override fun onVideoConfig(cfg: FfiVideoConfig) {
            // Hot path: push directly to MediaCodec worker thread, zero Compose allocations.
            videoDecoder.onVideoConfig(
                codecMime = cfg.codec.toMimeType(),
                width = cfg.width.toInt(),
                height = cfg.height.toInt(),
                sps = cfg.sps,
                pps = cfg.pps,
                hdr10 = cfg.hdr10,
                yuv444 = cfg.yuv444,
            )
        }

        override fun onVideoAu(au: FfiVideoAu) {
            // Hot path: O(1) bounded queue offer directly to MediaCodec worker thread.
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
            // Hot path: direct non-blocking enqueue into low-latency AudioPlayer thread.
            audioPlayer.enqueueOpus(
                opusFrame = packet.data,
                ptsUs = packet.ptsUs.toLong(),
            )
        }

        override fun onCursor(cursor: FfiCursorState) {
            onRemoteCursorCallback?.invoke(cursor)
            val hidden = !cursor.visible || cursor.shape == FfiCursorShape.HIDDEN
            if (_cursorHidden.value != hidden) {
                _cursorHidden.value = hidden
            }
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

        override fun onStats(stats: FfiSessionStats) {
            _stats.value = stats
        }

        override fun onError(code: String, message: String) {
            _errorMessage.value = formatFfiError(code, message)
        }
    }

    private val macroCallbacks = object : MacroCallbacks {
        override fun sendKey(code: String, pressed: Boolean) {
            this@CoreBridge.sendKey(code, pressed)
        }

        override fun sendShortcut(codes: List<String>) {
            this@CoreBridge.sendShortcut(codes)
        }

        override fun sendText(text: String) {
            this@CoreBridge.sendText(text)
        }

        override fun releaseAllKeys() {
            this@CoreBridge.releaseAllKeys()
        }
    }

    private fun validateSignalingUrl(raw: String): SignalingUrlValidator.ValidationResult =
        SignalingUrlValidator.validate(
            raw = raw,
            allowCleartextLocalDev = BuildConfig.DEBUG,
        )

    private fun observeNetworkKind() {
        val kind = detectNetworkKind()
        _currentNetworkKind.value = kind
        applyNetworkDefaultIfUncustomized(kind)
        val cm = runCatching { appContext.getSystemService(ConnectivityManager::class.java) }.getOrNull() ?: return
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) = refreshNetworkKind()
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) = refreshNetworkKind()
            override fun onLost(network: Network) = refreshNetworkKind()
        }
        runCatching {
            val request = NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .build()
            cm.registerNetworkCallback(request, callback)
            networkCallback = callback
        }
    }

    private fun refreshNetworkKind() {
        val kind = detectNetworkKind()
        if (_currentNetworkKind.value != kind) _currentNetworkKind.value = kind
        applyNetworkDefaultIfUncustomized(kind)
    }

    private fun applyNetworkDefaultIfUncustomized(kind: MobileNetworkKind) {
        val snap = prefsStore.state.value
        if (snap.streamConfigCustomized) return
        val previous = snap.defaultFps
        prefsStore.applyNetworkDefaultFpsIfUncustomized(kind)
        if (prefsStore.state.value.defaultFps != previous && isSessionActive(_sessionState.value)) {
            applyStreamOptions(buildStreamOptionsFromPrefs())
        }
    }

    fun notifyNetworkChanged() {
        refreshNetworkKind()
        if (!isSessionActive(_sessionState.value)) return
        bridgeScope.launch {
            runCatching { clientRef?.notifyNetworkChanged() }
                .onFailure { Log.w(TAG, "notifyNetworkChanged failed", it) }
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

    private suspend fun warmUpLocalState(): List<LocalVideoCodecCap> = localWarmUpMutex.withLock {
        tokenStore.warmUp()
        refreshNetworkKind()
        _cachedEmail.value = tokenStore.email.orEmpty()
        _deviceIdDisplay.value = tokenStore.deviceId
        _secureStorageAvailable.value = tokenStore.isEncrypted

        val existingCaps = probedCodecCaps
        if (existingCaps != null) {
            return@withLock existingCaps
        }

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

    fun warmUp() {
        bridgeScope.launch {
            runCatching { warmUpLocalState() }
                .onFailure { Log.w(TAG, "warmUp failed", it) }
        }
    }

    private suspend fun ensureClient(): TelekinClient {
        return clientInitMutex.withLock {
            clientRef?.let { return@withLock it }
            val localCaps = warmUpLocalState()
            val validation = validateSignalingUrl(prefsStore.signalingWsUrl)
            val normalizedUrl = validation.normalizedUrl
                ?: throw IllegalArgumentException(
                    validation.error ?: appContext.getString(R.string.error_cleartext_not_permitted),
                )

            val created = TelekinClient(nativeListener)
            try {
                // Pass empty tokenDir so telekin-core never writes plaintext session.json on Android.
                created.configure(normalizedUrl, "")
                created.setDeviceInfo(
                    deviceId = tokenStore.deviceId,
                    displayName = buildDeviceDisplayName(),
                    isTablet = isTabletDevice(appContext),
                )
                val hdr10Display = displaySupportsHdr10
                val codecCaps = localCaps.map { cap ->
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
                        // Only advertise 10-bit/HDR10 end-to-end when both decoder and display support HDR10.
                        supports10bit = cap.supports10Bit && hdr10Display,
                    )
                }
                created.reportCodecCaps(codecCaps)
            } catch (t: Throwable) {
                runCatching { created.close() }
                throw t
            }
            clientRef = created
            created
        }
    }

    fun restoreSession() {
        bridgeScope.launch {
            _initializing.value = true
            _authBusy.value = true
            try {
                warmUpLocalState()
                val validation = validateSignalingUrl(prefsStore.signalingWsUrl)
                val normalizedUrl = validation.normalizedUrl
                if (!validation.valid || normalizedUrl == null) {
                    _errorMessage.value =
                        validation.error ?: appContext.getString(R.string.error_cleartext_not_permitted)
                    _user.value = null
                    return@launch
                }

                val stored = tokenStore.loadSessionForServer(normalizedUrl)
                if (stored == null) {
                    _user.value = null
                    return@launch
                }

                val client = ensureClient()
                val restored = client.restoreSessionWithToken(stored.accessToken)
                _user.value = restored
                if (restored != null) {
                    _cachedEmail.value = restored.email
                    runCatching { client.listDevices() }.onSuccess { list ->
                        _hosts.value = list.hosts
                        _activeHostId.value = list.activeHostId
                    }
                } else {
                    tokenStore.clearSession()
                }
            } catch (t: Throwable) {
                Log.w(TAG, "restoreSession failed", t)
                _user.value = null
            } finally {
                _authBusy.value = false
                _initializing.value = false
            }
        }
    }

    fun login(email: String, password: String) {
        val cleanEmail = email.trim()
        if (cleanEmail.isEmpty() || password.isEmpty()) {
            _errorMessage.value = "请输入邮箱和密码"
            return
        }
        bridgeScope.launch {
            _authBusy.value = true
            _errorMessage.value = null
            try {
                val validation = validateSignalingUrl(prefsStore.signalingWsUrl)
                val normalizedUrl = validation.normalizedUrl
                    ?: throw IllegalArgumentException(
                        validation.error ?: appContext.getString(R.string.error_cleartext_not_permitted),
                    )
                val client = ensureClient()
                val session: FfiAuthSession = client.login(cleanEmail, password)
                tokenStore.saveSession(
                    accessToken = session.accessToken,
                    email = session.user.email,
                    userId = session.user.userId,
                    displayName = session.user.displayName,
                    serverUrl = normalizedUrl,
                )
                _cachedEmail.value = session.user.email
                _deviceIdDisplay.value = tokenStore.deviceId
                _secureStorageAvailable.value = tokenStore.isEncrypted
                _user.value = session.user
                runCatching { client.listDevices() }.onSuccess { list ->
                    _hosts.value = list.hosts
                    _activeHostId.value = list.activeHostId
                }
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "登录失败")
            } finally {
                _authBusy.value = false
            }
        }
    }

    fun register(
        email: String,
        password: String,
        displayName: String?,
        code: String?,
    ) {
        val cleanEmail = email.trim()
        if (cleanEmail.isEmpty() || password.isEmpty()) {
            _errorMessage.value = "请输入邮箱和密码"
            return
        }
        bridgeScope.launch {
            _authBusy.value = true
            _errorMessage.value = null
            try {
                val validation = validateSignalingUrl(prefsStore.signalingWsUrl)
                val normalizedUrl = validation.normalizedUrl
                    ?: throw IllegalArgumentException(
                        validation.error ?: appContext.getString(R.string.error_cleartext_not_permitted),
                    )
                val client = ensureClient()
                val session = client.register(
                    email = cleanEmail,
                    password = password,
                    displayName = displayName?.trim()?.takeIf { it.isNotEmpty() },
                    code = code?.trim()?.takeIf { it.isNotEmpty() },
                )
                tokenStore.saveSession(
                    accessToken = session.accessToken,
                    email = session.user.email,
                    userId = session.user.userId,
                    displayName = session.user.displayName,
                    serverUrl = normalizedUrl,
                )
                _cachedEmail.value = session.user.email
                _deviceIdDisplay.value = tokenStore.deviceId
                _secureStorageAvailable.value = tokenStore.isEncrypted
                _user.value = session.user
                runCatching { client.listDevices() }.onSuccess { list ->
                    _hosts.value = list.hosts
                    _activeHostId.value = list.activeHostId
                }
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "注册失败")
            } finally {
                _authBusy.value = false
            }
        }
    }

    suspend fun requestRegisterCode(email: String): Result<FfiEmailCodeResult> {
        val cleanEmail = email.trim()
        if (cleanEmail.isEmpty()) {
            val msg = "请输入邮箱地址"
            _errorMessage.value = msg
            return Result.failure(IllegalArgumentException(msg))
        }
        return withContext(Dispatchers.IO) {
            _errorMessage.value = null
            try {
                val res = ensureClient().requestRegisterCode(cleanEmail)
                Result.success(res)
            } catch (t: Throwable) {
                val msg = formatThrowable(t, "发送验证码失败")
                _errorMessage.value = msg
                Result.failure(RuntimeException(msg, t))
            }
        }
    }

    suspend fun requestPasswordReset(email: String): Result<FfiEmailCodeResult> {
        val cleanEmail = email.trim()
        if (cleanEmail.isEmpty()) {
            val msg = "请输入邮箱地址"
            _errorMessage.value = msg
            return Result.failure(IllegalArgumentException(msg))
        }
        return withContext(Dispatchers.IO) {
            _errorMessage.value = null
            try {
                val res = ensureClient().requestPasswordReset(cleanEmail)
                Result.success(res)
            } catch (t: Throwable) {
                val msg = formatThrowable(t, "发送重置验证码失败")
                _errorMessage.value = msg
                Result.failure(RuntimeException(msg, t))
            }
        }
    }

    suspend fun confirmPasswordReset(
        email: String,
        code: String,
        newPassword: String,
    ): Result<Unit> {
        val cleanEmail = email.trim()
        val cleanCode = code.trim()
        if (cleanEmail.isEmpty() || cleanCode.isEmpty() || newPassword.isEmpty()) {
            val msg = "请完整填写邮箱、验证码与新密码"
            _errorMessage.value = msg
            return Result.failure(IllegalArgumentException(msg))
        }
        return withContext(Dispatchers.IO) {
            _authBusy.value = true
            _errorMessage.value = null
            try {
                ensureClient().confirmPasswordReset(cleanEmail, cleanCode, newPassword)
                Result.success(Unit)
            } catch (t: Throwable) {
                val msg = formatThrowable(t, "重置密码失败")
                _errorMessage.value = msg
                Result.failure(RuntimeException(msg, t))
            } finally {
                _authBusy.value = false
            }
        }
    }

    fun logout() {
        stopRunningMacro()
        bridgeScope.launch {
            _authBusy.value = true
            try {
                clientRef?.let { client ->
                    runCatching { client.logout() }
                }
            } finally {
                tokenStore.clearSession()
                _cachedEmail.value = ""
                _user.value = null
                _hosts.value = emptyList()
                _activeHostId.value = null
                _sessionState.value = FfiSessionState.IDLE
                resetSessionEphemeralState(clearHostId = true)
                syncSessionForegroundService(FfiSessionState.IDLE)
                _authBusy.value = false
            }
        }
    }

    fun refreshDevices() {
        bridgeScope.launch {
            try {
                val client = ensureClient()
                runCatching { client.refreshHosts() }
                val list = client.listDevices()
                _hosts.value = list.hosts
                _activeHostId.value = list.activeHostId
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "刷新设备列表失败")
            }
        }
    }

    fun unbindHost(hostId: String) {
        bridgeScope.launch {
            try {
                val client = ensureClient()
                client.unbindHost(hostId)
                val list = client.listDevices()
                _hosts.value = list.hosts
                _activeHostId.value = list.activeHostId
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "解绑主机失败")
            }
        }
    }

    fun connectToHost(hostId: String, forceSwitch: Boolean = false) {
        val opts = buildStreamOptionsFromPrefs()
        _currentStreamOptions.value = opts
        _sessionHostId.value = hostId
        lastConnectHostId = hostId
        _sessionDetail.value = null
        _consentState.value = null
        _errorMessage.value = null
        _sessionState.value = FfiSessionState.CONNECTING
        syncSessionForegroundService(FfiSessionState.CONNECTING)

        bridgeScope.launch {
            try {
                val client = ensureClient()
                audioPlayer.setMuted(!opts.audioEnabled)
                if (forceSwitch) {
                    client.requestControlForce(hostId, opts)
                } else {
                    client.requestControl(hostId, opts)
                }
            } catch (t: Throwable) {
                val msg = formatThrowable(t, "发起连接失败")
                _sessionDetail.value = msg
                _sessionState.value = FfiSessionState.FAILED
                _errorMessage.value = msg
                syncSessionForegroundService(FfiSessionState.FAILED)
            }
        }
    }

    fun retryLastConnection() {
        val hostId = _sessionHostId.value ?: lastConnectHostId ?: return
        connectToHost(hostId, forceSwitch = false)
    }

    fun dismissSession() {
        _sessionState.value = FfiSessionState.IDLE
        resetSessionEphemeralState(clearHostId = true)
        syncSessionForegroundService(FfiSessionState.IDLE)
    }

    fun cancelConnect() {
        stopRunningMacro()
        bridgeScope.launch {
            try {
                clientRef?.cancelControl()
            } catch (t: Throwable) {
                Log.w(TAG, "cancelControl failed", t)
            } finally {
                _sessionState.value = FfiSessionState.IDLE
                resetSessionEphemeralState(clearHostId = true)
                syncSessionForegroundService(FfiSessionState.IDLE)
            }
        }
    }

    private fun launchDisconnectJob(): Job {
        stopRunningMacro()
        var jobToStart: Job? = null
        val job = synchronized(disconnectLock) {
            activeDisconnectJob?.takeIf { it.isActive }?.let { return it }
            val created = bridgeScope.launch(start = CoroutineStart.LAZY) {
                try {
                    clientRef?.releaseAllKeys()
                    clientRef?.disconnect()
                } catch (t: Throwable) {
                    Log.w(TAG, "disconnect failed", t)
                } finally {
                    _sessionState.value = FfiSessionState.IDLE
                    resetSessionEphemeralState(clearHostId = true)
                    syncSessionForegroundService(FfiSessionState.IDLE)
                    val self = coroutineContext[Job]
                    synchronized(disconnectLock) {
                        if (activeDisconnectJob === self) {
                            activeDisconnectJob = null
                        }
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
        launchDisconnectJob()
    }

    suspend fun disconnectAndAwait(timeoutMs: Long = 2_500L) {
        val job = launchDisconnectJob()
        val completed = withTimeoutOrNull(timeoutMs.coerceAtLeast(100L)) {
            job.join()
            true
        }
        if (completed == null) {
            Log.w(TAG, "disconnectAndAwait timed out after ${timeoutMs}ms; resetting local state")
            _sessionState.value = FfiSessionState.IDLE
            resetSessionEphemeralState(clearHostId = true)
            syncSessionForegroundService(FfiSessionState.IDLE)
        }
    }

    fun onForegroundServiceTimeout(reason: String) {
        val detail = reason.trim().ifEmpty { appContext.getString(R.string.service_timeout_detail) }
        Log.w(TAG, "Foreground service timeout: $detail")
        stopRunningMacro()
        lastActiveServiceState = false
        _errorMessage.value = detail
        _sessionDetail.value = detail
        if (isSessionActive(_sessionState.value)) {
            bridgeScope.launch {
                try {
                    clientRef?.releaseAllKeys()
                    clientRef?.disconnect()
                } catch (t: Throwable) {
                    Log.w(TAG, "disconnect on FGS timeout failed", t)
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
        Log.e(TAG, "Foreground session service failed to start", cause)
        lastActiveServiceState = false
        val detail = cause.message?.takeIf { it.isNotBlank() }
        _errorMessage.value = if (detail != null) {
            "无法启动后台会话保活服务（$detail），切到后台后连接可能会中断"
        } else {
            "无法启动后台会话保活服务，切到后台后连接可能会中断"
        }
    }

    fun applyStreamOptions(opts: FfiStreamOptions) {
        val (effectiveOpts, downgradeNotice) = enforceLocalCapabilities(opts)
        _currentStreamOptions.value = effectiveOpts
        if (downgradeNotice != null) {
            _errorMessage.value = downgradeNotice
        }
        audioPlayer.setMuted(!effectiveOpts.audioEnabled)
        if (isSessionActive(_sessionState.value)) {
            audioPlayer.setVoiceAec(
                enabled = effectiveOpts.audioProcessingMode == FfiAudioProcessingMode.VOICE_AEC,
                context = appContext,
            )
        }
        bridgeScope.launch {
            try {
                clientRef?.setStreamConfig(effectiveOpts)
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "更新串流设置失败")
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
        if (!enabled && prefsStore.defaultFps > QualityMath.FPS_MAX) prefsStore.setStreamFps(QualityMath.FPS_MAX)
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

    fun dismissStreamClampNotice() {
        _streamClampNotice.value = null
    }

    fun dismissStreamMigrationNotice() {
        prefsStore.dismissStreamMigrationNotice()
    }

    private fun refreshStreamOptionsFromPrefs() {
        val next = buildStreamOptionsFromPrefs()
        if (_currentStreamOptions.value == next) {
            audioPlayer.setMuted(!next.audioEnabled)
            return
        }
        applyStreamOptions(next)
    }

    fun setSessionAudioEnabled(enabled: Boolean) {
        prefsStore.audioEnabled = enabled
        val updated = _currentStreamOptions.value.copy(audioEnabled = enabled)
        applyStreamOptions(updated)
    }

    fun setSessionVoiceAec(enabled: Boolean) {
        prefsStore.voiceAec = enabled
        val mode = if (enabled) {
            FfiAudioProcessingMode.VOICE_AEC
        } else {
            FfiAudioProcessingMode.RAW_STEREO
        }
        val updated = _currentStreamOptions.value.copy(audioProcessingMode = mode)
        applyStreamOptions(updated)
    }

    fun setSessionMuteHostAudio(muted: Boolean) {
        val updated = _currentStreamOptions.value.copy(muteHostAudio = muted)
        applyStreamOptions(updated)
    }

    fun selectMonitor(index: UInt) {
        _currentStreamOptions.update { it.copy(monitorIndex = index) }
        bridgeScope.launch {
            try {
                clientRef?.selectMonitor(index)
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "切换显示器失败")
            }
        }
    }

    fun requestKeyframe() {
        bridgeScope.launch {
            runCatching { clientRef?.requestKeyframe() }
        }
    }

    fun setPrivacyScreen(enabled: Boolean) {
        bridgeScope.launch {
            try {
                clientRef?.setPrivacyScreen(enabled)
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "切换隐私黑屏失败")
            }
        }
    }

    fun sendSas() {
        bridgeScope.launch {
            try {
                clientRef?.sendSas()
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "发送 Ctrl+Alt+Del 失败")
            }
        }
    }

    fun sendClipboard(text: String) {
        bridgeScope.launch {
            try {
                clientRef?.sendClipboardText(text)
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "发送剪贴板失败")
            }
        }
    }

    fun sendPointerMove(x: Double, y: Double) {
        val client = clientRef ?: return
        inputScope.launch {
            runCatching { client.sendPointerMove(x.coerceIn(0.0, 1.0), y.coerceIn(0.0, 1.0)) }
        }
    }

    fun sendPointerRelative(dx: Double, dy: Double) {
        val client = clientRef ?: return
        if (!dx.isFinite() || !dy.isFinite()) return
        inputScope.launch {
            runCatching { client.sendPointerRelative(dx, dy) }
        }
    }

    fun sendMouseButton(
        button: FfiMouseButton,
        pressed: Boolean,
        x: Double? = null,
        y: Double? = null,
    ) {
        val client = clientRef ?: return
        inputScope.launch {
            runCatching {
                client.sendMouseButton(
                    button = button,
                    pressed = pressed,
                    x = x?.coerceIn(0.0, 1.0),
                    y = y?.coerceIn(0.0, 1.0),
                )
            }
        }
    }

    fun sendMouseButtonImmediate(
        button: FfiMouseButton,
        pressed: Boolean,
        x: Double? = null,
        y: Double? = null,
    ) {
        sendMouseButton(button = button, pressed = pressed, x = x, y = y)
    }

    fun sendMouseWheel(deltaX: Double, deltaY: Double) {
        val client = clientRef ?: return
        inputScope.launch {
            runCatching { client.sendMouseWheel(deltaX, deltaY) }
        }
    }

    fun sendKey(code: String, pressed: Boolean) {
        val client = clientRef ?: return
        if (code.isBlank()) return
        inputScope.launch {
            runCatching { client.sendKey(code, pressed) }
        }
    }

    fun sendShortcut(codes: List<String>) {
        val client = clientRef ?: return
        if (codes.isEmpty()) return
        inputScope.launch {
            runCatching { client.sendShortcut(codes) }
        }
    }

    fun sendText(text: String) {
        val client = clientRef ?: return
        if (text.isEmpty()) return
        inputScope.launch {
            runCatching { client.sendText(text) }
        }
    }

    fun releaseAllKeys() {
        val client = clientRef ?: return
        inputScope.launch {
            runCatching { client.releaseAllKeys() }
        }
    }

    fun triggerNamedShortcut(item: NamedRemoteShortcut) {
        if (clientRef == null || _sessionState.value != FfiSessionState.CONNECTED) return
        val sanitized = MacroEngine.sanitizeNamedShortcut(item) ?: return
        if (sanitized.kind == NamedShortcutKind.SHORTCUT) {
            sendShortcut(sanitized.codes)
            return
        }

        var jobToStart: Job? = null
        synchronized(macroLock) {
            activeMacroJob?.cancel()
            _runningMacroName.value = sanitized.name
            val job = bridgeScope.launch(start = CoroutineStart.LAZY) {
                try {
                    MacroEngine.executeNamedShortcut(sanitized, macroCallbacks)
                } catch (_: CancellationException) {
                    // MacroEngine already invokes releaseAllKeys() before rethrowing.
                } catch (t: Throwable) {
                    Log.w(TAG, "Macro '${sanitized.name}' execution failed", t)
                    releaseAllKeys()
                } finally {
                    val self = coroutineContext[Job]
                    synchronized(macroLock) {
                        if (activeMacroJob === self) {
                            activeMacroJob = null
                            _runningMacroName.value = null
                        }
                    }
                }
            }
            activeMacroJob = job
            jobToStart = job
        }
        jobToStart?.start()
    }

    fun triggerNamedShortcutById(id: String) {
        val targetId = id.trim()
        if (targetId.isEmpty()) return
        val item = prefsStore.state.value.namedShortcuts.firstOrNull { it.id == targetId } ?: return
        triggerNamedShortcut(item)
    }

    fun stopRunningMacro() {
        val jobToCancel: Job?
        synchronized(macroLock) {
            jobToCancel = activeMacroJob
            activeMacroJob = null
            _runningMacroName.value = null
        }
        if (jobToCancel != null) {
            jobToCancel.cancel()
            releaseAllKeys()
        }
    }

    fun sendFileFromUri(uri: Uri) {
        bridgeScope.launch {
            try {
                val client = ensureClient()
                val stagedFile = stageContentUriToCache(uri)
                client.sendFile(stagedFile.absolutePath)
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "发送文件失败")
            }
        }
    }

    fun cancelFileTransfer(id: String) {
        bridgeScope.launch {
            try {
                clientRef?.cancelFileTransfer(id)
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "取消文件传输失败")
            }
        }
    }

    fun updateSignalingUrl(url: String): Result<String> {
        val plan = SignalingServerSwitchPolicy.evaluate(
            previousRawUrl = prefsStore.signalingWsUrl,
            requestedRawUrl = url,
            allowCleartextLocalDev = BuildConfig.DEBUG,
        )
        val normalizedNewUrl = plan.normalizedUrl
        if (!plan.valid || normalizedNewUrl == null) {
            val err = plan.error ?: appContext.getString(R.string.error_cleartext_not_permitted)
            _errorMessage.value = err
            return Result.failure(IllegalArgumentException(err))
        }

        prefsStore.signalingWsUrl = normalizedNewUrl
        _errorMessage.value = null

        if (plan.mustClearCredentialsAndForceRelogin) {
            // Immediately clear UI & active session state synchronously so the app transitions
            // straight to re-login without waiting for network I/O against the previous server.
            stopRunningMacro()
            _cachedEmail.value = ""
            _user.value = null
            _hosts.value = emptyList()
            _activeHostId.value = null
            _sessionState.value = FfiSessionState.IDLE
            resetSessionEphemeralState(clearHostId = true)
            syncSessionForegroundService(FfiSessionState.IDLE)
        }

        bridgeScope.launch {
            try {
                clientInitMutex.withLock {
                    if (plan.mustClearCredentialsAndForceRelogin) {
                        tokenStore.clearSession()
                        val existing = clientRef
                        if (existing != null) {
                            runCatching { existing.releaseAllKeys() }
                            // TelekinCoreClient::configure clears in-memory access_token, tears down
                            // any active session, and stops the previous signaling WS atomically
                            // whenever the server base URL changes.
                            existing.configure(normalizedNewUrl, "")
                        }
                    } else {
                        clientRef?.configure(normalizedNewUrl, "")
                    }
                }
            } catch (t: Throwable) {
                _errorMessage.value = formatThrowable(t, "更新服务器地址失败")
            }
        }
        return Result.success(normalizedNewUrl)
    }

    fun clearError() {
        _errorMessage.value = null
    }

    fun currentHostSummary(): FfiHostSummary? {
        val id = _sessionHostId.value ?: return null
        return _hosts.value.firstOrNull { it.hostId == id }
    }

    fun shutdown() {
        if (!shutdownCalled.compareAndSet(false, true)) return
        stopRunningMacro()
        syncSessionForegroundService(FfiSessionState.IDLE)
        runCatching { videoDecoder.release() }
        runCatching { audioPlayer.release() }
        runCatching { clientRef?.shutdown() }
        runCatching { clientRef?.close() }
        runCatching {
            networkCallback?.let { cb ->
                appContext.getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(cb)
            }
        }
        networkCallback = null
        clientRef = null
        inputScope.cancel()
        inputExecutor.shutdown()
        bridgeScope.cancel()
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
            colorDepth = snap.defaultColorDepth.toFfi(),
            embedCursor = false,
            audioProcessingMode = if (snap.voiceAec) {
                FfiAudioProcessingMode.VOICE_AEC
            } else {
                FfiAudioProcessingMode.RAW_STEREO
            },
            muteHostAudio = false,
        )
        return enforceLocalCapabilities(raw).first
    }

    private fun enforceLocalCapabilities(opts: FfiStreamOptions): Pair<FfiStreamOptions, String?> {
        val deviceSupport = if (probedCodecCaps != null) _deviceCodecSupport.value else null
        val customBitrate = prefsStore.state.value.customBitrateKbps
        val input = QualityProfileInput(
            codec = opts.codec.toPref(),
            chroma = opts.chroma.toPref(),
            colorDepth = opts.colorDepth.toPref(),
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

    private fun resetSessionEphemeralState(clearHostId: Boolean) {
        stopRunningMacro()
        synchronized(decoderFallbackLock) {
            attemptedDecoderFallbackKeys.clear()
        }
        if (clearHostId) {
            _sessionHostId.value = null
        }
        _sessionDetail.value = null
        _consentState.value = null
        _featureState.value = null
        _stats.value = null
        _renderedFps.value = 0
        _videoSize.value = 0 to 0
        _cursorHidden.value = false
        _fileTransfers.value = emptyList()
        videoDecoder.auQueue.clear()
        audioPlayer.setVoiceAec(false, appContext)
    }

    private fun syncSessionForegroundService(state: FfiSessionState) {
        val shouldRun = isSessionActive(state)
        if (shouldRun == lastActiveServiceState) return
        lastActiveServiceState = shouldRun
        if (shouldRun) {
            if (!TelekinSessionService.start(appContext) { cause ->
                    onForegroundServiceStartFailed(cause)
                }
            ) {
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
        val activeIds = _fileTransfers.value
            .filter {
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

    companion object {
        private const val TAG = "CoreBridge"
        private const val OUTGOING_TRANSFER_CACHE_DIR = "outgoing_transfers"
        private const val TRANSFER_CACHE_TTL_MS = 30 * 60 * 1000L

        fun isSessionActive(state: FfiSessionState): Boolean = when (state) {
            FfiSessionState.CONNECTING,
            FfiSessionState.PENDING_CONSENT,
            FfiSessionState.NEGOTIATING,
            FfiSessionState.CONNECTED -> true
            else -> false
        }

        fun FfiVideoCodec.toMimeType(): String = when (this) {
            FfiVideoCodec.H264 -> MIME_VIDEO_AVC
            FfiVideoCodec.H265 -> MIME_VIDEO_HEVC
            FfiVideoCodec.AV1 -> MIME_VIDEO_AV1
        }

        private fun buildDeviceDisplayName(): String {
            val manufacturer = Build.MANUFACTURER.orEmpty().trim()
            val model = Build.MODEL.orEmpty().trim()
            if (model.isEmpty()) return manufacturer.ifEmpty { "Android" }
            if (manufacturer.isEmpty()) return model
            return if (model.lowercase(Locale.ROOT).startsWith(manufacturer.lowercase(Locale.ROOT))) {
                model
            } else {
                "$manufacturer $model"
            }
        }

        private fun isTabletDevice(context: Context): Boolean =
            context.resources.configuration.smallestScreenWidthDp >= 600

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
