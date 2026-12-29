package com.bugyuan64.telekin.service

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.LifecycleService
import androidx.lifecycle.lifecycleScope
import com.bugyuan64.telekin.MainActivity
import com.bugyuan64.telekin.R
import com.bugyuan64.telekin.TelekinApp
import com.bugyuan64.telekin.core.CoreBridge
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.telekin_core.FfiSessionState
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Foreground service keeping active Telekin WebRTC remote sessions alive, holding a
 * partial WakeLock, and observing Android network transitions (Wi-Fi <-> 5G) to trigger
 * ICE restart inside `telekin-core`.
 */
class TelekinSessionService : LifecycleService() {

    private lateinit var coreBridge: CoreBridge
    private var notificationManager: NotificationManager? = null
    private var connectivityManager: ConnectivityManager? = null
    private var wakeLock: PowerManager.WakeLock? = null

    private var networkCallbackRegistered = false
    private val initialNetworkSeen = AtomicBoolean(false)
    @Volatile
    private var baselineNetwork: Network? = null
    private val disconnectInProgress = AtomicBoolean(false)
    @Volatile
    private var isForeground = false
    @Volatile
    private var latestStopStartId = -1
    private var lastNotificationUpdateMs = 0L
    private var lastNotifiedSummary: String? = null
    private var observerJob: Job? = null
    private var wakeLockRenewalJob: Job? = null

    private val mainHandler = Handler(Looper.getMainLooper())
    private val networkChangeRunnable = Runnable {
        if (CoreBridge.isSessionActive(coreBridge.sessionState.value)) {
            coreBridge.notifyNetworkChanged()
        }
    }
    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            // 注册默认网络回调时系统会立即对已存在网络回调一次 onAvailable，这不是网络切换。
            if (!initialNetworkSeen.getAndSet(true) && baselineNetwork == null) {
                baselineNetwork = network
                return
            }
            if (baselineNetwork != network) {
                baselineNetwork = network
                scheduleTrailingNetworkChange()
            }
        }

        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            // 仅在已验证网络发生切换（不同 Network 句柄）或从丢失恢复时触发，避免重复 validated 回调触发 ICE Restart。
            if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)) {
                val prev = baselineNetwork
                if (prev != network) {
                    baselineNetwork = network
                    if (initialNetworkSeen.getAndSet(true)) {
                        scheduleTrailingNetworkChange()
                    }
                }
            }
        }

        override fun onLost(network: Network) {
            if (baselineNetwork == network) {
                baselineNetwork = null
            }
            if (initialNetworkSeen.get()) {
                scheduleTrailingNetworkChange()
            }
        }
    }

    private fun scheduleTrailingNetworkChange() {
        if (!CoreBridge.isSessionActive(coreBridge.sessionState.value)) return
        mainHandler.removeCallbacks(networkChangeRunnable)
        mainHandler.postDelayed(networkChangeRunnable, NETWORK_DEBOUNCE_MS)
    }

    override fun onCreate() {
        super.onCreate()
        isRunning.set(true)
        coreBridge = (application as TelekinApp).coreBridge
        notificationManager = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
        connectivityManager = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager

        ensureNotificationChannel()
        registerNetworkObserver()
        observeSessionTelemetry()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        super.onStartCommand(intent, flags, startId)
        if (intent == null) {
            stopSessionForeground()
            stopSelf(startId)
            return START_NOT_STICKY
        }

        when (intent.action) {
            ACTION_DISCONNECT -> {
                latestStopStartId = startId
                if (disconnectInProgress.compareAndSet(false, true)) {
                    stopWakeLockRenewal()
                    lifecycleScope.launch {
                        try {
                            coreBridge.disconnectAndAwait(timeoutMs = DISCONNECT_AWAIT_TIMEOUT_MS)
                        } finally {
                            disconnectInProgress.set(false)
                            stopSessionForeground()
                            stopSelf(latestStopStartId)
                        }
                    }
                }
                return START_NOT_STICKY
            }

            ACTION_STOP -> {
                if (CoreBridge.isSessionActive(coreBridge.sessionState.value)) {
                    latestStopStartId = startId
                    if (disconnectInProgress.compareAndSet(false, true)) {
                        stopWakeLockRenewal()
                        lifecycleScope.launch {
                            try {
                                coreBridge.disconnectAndAwait(timeoutMs = STOP_AWAIT_TIMEOUT_MS)
                            } finally {
                                disconnectInProgress.set(false)
                                stopSessionForeground()
                                stopSelf(latestStopStartId)
                            }
                        }
                    }
                } else {
                    stopSessionForeground()
                    stopSelf(startId)
                }
                return START_NOT_STICKY
            }

            ACTION_START -> {
                if (!CoreBridge.isSessionActive(coreBridge.sessionState.value)) {
                    if (!isForeground) {
                        satisfyForegroundContractForImmediateStop()
                    }
                    stopSessionForeground()
                    stopSelf(startId)
                    return START_NOT_STICKY
                }
                if (startSessionForeground()) {
                    acquireWakeLock()
                    startWakeLockRenewal()
                }
                return START_NOT_STICKY
            }

            else -> {
                if (!CoreBridge.isSessionActive(coreBridge.sessionState.value)) {
                    stopSessionForeground()
                    stopSelf(startId)
                    return START_NOT_STICKY
                }
                if (startSessionForeground()) {
                    acquireWakeLock()
                    startWakeLockRenewal()
                }
                return START_NOT_STICKY
            }
        }
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.w(TAG, "Foreground service timeout reached (startId=$startId, fgsType=$fgsType)")
        coreBridge.onForegroundServiceTimeout(getString(R.string.service_timeout_detail))
        stopWakeLockRenewal()
        stopSessionForeground()
        stopSelf(startId)
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        Log.i(TAG, "Task removed; releasing keys and disconnecting active session")
        coreBridge.releaseAllKeys()
        if (CoreBridge.isSessionActive(coreBridge.sessionState.value)) {
            coreBridge.disconnect()
        }
        stopSessionForeground()
        stopSelf()
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
        observerJob?.cancel()
        observerJob = null
        stopWakeLockRenewal()
        unregisterNetworkObserver()
        stopSessionForeground()
        isRunning.set(false)
        super.onDestroy()
    }

    private fun startSessionForeground(): Boolean {
        val notification = buildNotification(
            hostName = resolveCurrentHostName(),
            state = coreBridge.sessionState.value,
            rttMs = coreBridge.stats.value?.rttMs?.toInt(),
            fps = coreBridge.renderedFps.value,
        )
        val serviceType = foregroundServiceType()
        return try {
            ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, serviceType)
            isForeground = true
            true
        } catch (t: Throwable) {
            // 若麦克风 FGS 类型因后台/权限时序被拒，降级为 dataSync 维持会话。
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
                serviceType != ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
            ) {
                try {
                    ServiceCompat.startForeground(
                        this,
                        NOTIFICATION_ID,
                        notification,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
                    )
                    isForeground = true
                    return true
                } catch (fallback: Throwable) {
                    Log.w(TAG, "Foreground dataSync fallback failed", fallback)
                }
            }
            Log.e(TAG, "Unable to enter foreground service state", t)
            isForeground = false
            stopWakeLockRenewal()
            releaseWakeLock()
            coreBridge.onForegroundServiceStartFailed(t)
            stopSelf()
            false
        }
    }

    private fun foregroundServiceType(): Int {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return 0
        var serviceType = ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
        val micGranted = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED
        val micEnabled = coreBridge.prefsStore.micUplinkEnabled
        if (micGranted && micEnabled && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            serviceType = serviceType or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        }
        return serviceType
    }

    private fun satisfyForegroundContractForImmediateStop() {
        val notification = buildNotification(
            hostName = resolveCurrentHostName(),
            state = coreBridge.sessionState.value,
            rttMs = null,
            fps = 0,
        )
        val serviceType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
        } else {
            0
        }
        try {
            ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, serviceType)
            isForeground = true
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to satisfy transient foreground contract before immediate stop", t)
            isForeground = false
        }
    }

    private fun stopSessionForeground() {
        isForeground = false
        stopWakeLockRenewal()
        releaseWakeLock()
        try {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        } catch (t: Throwable) {
            Log.w(TAG, "stopForeground failed", t)
        }
    }

    private fun observeSessionTelemetry() {
        observerJob?.cancel()
        observerJob = lifecycleScope.launch {
            combine(
                coreBridge.sessionState,
                coreBridge.sessionHostId,
                coreBridge.bindings,
                coreBridge.stats,
                coreBridge.renderedFps,
            ) { state, hostId, bindings, stats, renderedFps ->
                val hostName = bindings.firstOrNull { it.hostId == hostId }?.hostName
                    ?: hostId
                    ?: "远程主机"
                TelemetrySnapshot(
                    state = state,
                    hostName = hostName,
                    rttMs = stats?.rttMs?.toInt(),
                    fps = if (renderedFps > 0) renderedFps else (stats?.videoFps?.toInt() ?: 0),
                )
            }.collect { snap ->
                if (!CoreBridge.isSessionActive(snap.state)) {
                    if (isForeground && !disconnectInProgress.get()) {
                        stopSessionForeground()
                        stopSelf()
                    }
                    return@collect
                }
                if (!isForeground) {
                    return@collect
                }

                val summaryKey = "${snap.state}|${snap.hostName}|${snap.rttMs}|${snap.fps}"
                val now = SystemClock.elapsedRealtime()
                if (summaryKey != lastNotifiedSummary &&
                    (now - lastNotificationUpdateMs >= NOTIFICATION_THROTTLE_MS ||
                        lastNotifiedSummary == null)
                ) {
                    lastNotifiedSummary = summaryKey
                    lastNotificationUpdateMs = now
                    val notification = buildNotification(
                        hostName = snap.hostName,
                        state = snap.state,
                        rttMs = snap.rttMs,
                        fps = snap.fps,
                    )
                    runCatching {
                        notificationManager?.notify(NOTIFICATION_ID, notification)
                    }
                }
            }
        }
    }

    private fun buildNotification(
        hostName: String,
        state: FfiSessionState,
        rttMs: Int?,
        fps: Int,
    ): Notification {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val contentPendingIntent = PendingIntent.getActivity(
            this,
            REQ_OPEN_APP,
            openIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )

        val disconnectIntent = Intent(this, TelekinSessionService::class.java).apply {
            action = ACTION_DISCONNECT
        }
        val disconnectPendingIntent = PendingIntent.getService(
            this,
            REQ_DISCONNECT,
            disconnectIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )

        val title = "${getString(R.string.notification_session_title)} · $hostName"
        val body = when (state) {
            FfiSessionState.CONNECTED -> {
                val rttText = rttMs?.let { "${it}ms" } ?: "--ms"
                "已连接 · RTT $rttText · $fps FPS"
            }

            FfiSessionState.AUTHENTICATING -> "正在验证设备身份..."
            FfiSessionState.PENDING_CONSENT -> "等待电脑端确认接入..."
            FfiSessionState.NEGOTIATING -> "正在协商媒体通道..."
            FfiSessionState.CONNECTING -> "正在连接 $hostName..."
            else -> "远程会话活跃中"
        }

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_telekin)
            .setColor(0xFF1E8FFF.toInt())
            .setContentTitle(title)
            .setContentText(body)
            .setContentIntent(contentPendingIntent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .addAction(
                0,
                getString(R.string.notification_action_disconnect),
                disconnectPendingIntent,
            )
            .build()
    }

    private fun resolveCurrentHostName(): String {
        val hostId = coreBridge.sessionHostId.value
        return coreBridge.activeBinding.value?.hostName
            ?: coreBridge.bindings.value.firstOrNull { it.hostId == hostId }?.hostName
            ?: hostId
            ?: "远程主机"
    }

    private fun ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                getString(R.string.notification_channel_session_name),
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = getString(R.string.notification_channel_session_desc)
                setShowBadge(false)
            }
            notificationManager?.createNotificationChannel(channel)
        }
    }

    private fun acquireWakeLock() {
        if (!isForeground || !CoreBridge.isSessionActive(coreBridge.sessionState.value)) {
            releaseWakeLock()
            return
        }
        try {
            val lock = wakeLock ?: run {
                val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager ?: return
                pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKE_LOCK_TAG).apply {
                    setReferenceCounted(false)
                }.also { wakeLock = it }
            }
            lock.acquire(WAKE_LOCK_CHUNK_MS)
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to acquire session WakeLock", t)
        }
    }

    private fun startWakeLockRenewal() {
        wakeLockRenewalJob?.cancel()
        wakeLockRenewalJob = lifecycleScope.launch {
            while (isActive) {
                delay(WAKE_LOCK_RENEW_INTERVAL_MS)
                if (!isForeground || !CoreBridge.isSessionActive(coreBridge.sessionState.value)) {
                    releaseWakeLock()
                    break
                }
                acquireWakeLock()
            }
        }
    }

    private fun stopWakeLockRenewal() {
        wakeLockRenewalJob?.cancel()
        wakeLockRenewalJob = null
    }

    private fun releaseWakeLock() {
        val lock = wakeLock ?: return
        wakeLock = null
        try {
            if (lock.isHeld) {
                lock.release()
            }
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to release session WakeLock", t)
        }
    }

    private fun registerNetworkObserver() {
        if (networkCallbackRegistered) return
        val cm = connectivityManager ?: return
        try {
            cm.registerDefaultNetworkCallback(networkCallback)
            networkCallbackRegistered = true
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to register NetworkCallback", t)
        }
    }

    private fun unregisterNetworkObserver() {
        if (!networkCallbackRegistered) return
        networkCallbackRegistered = false
        baselineNetwork = null
        initialNetworkSeen.set(false)
        mainHandler.removeCallbacks(networkChangeRunnable)
        try {
            connectivityManager?.unregisterNetworkCallback(networkCallback)
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to unregister NetworkCallback", t)
        }
    }

    private data class TelemetrySnapshot(
        val state: FfiSessionState,
        val hostName: String,
        val rttMs: Int?,
        val fps: Int,
    )

    companion object {
        private const val TAG = "TelekinSessionService"
        private const val CHANNEL_ID = "telekin_remote_session"
        private const val NOTIFICATION_ID = 1001
        private const val WAKE_LOCK_TAG = "Telekin:SessionWakeLock"
        private const val WAKE_LOCK_CHUNK_MS = 10L * 60L * 1000L
        private const val WAKE_LOCK_RENEW_INTERVAL_MS = 5L * 60L * 1000L
        private const val DISCONNECT_AWAIT_TIMEOUT_MS = 2_500L
        private const val STOP_AWAIT_TIMEOUT_MS = 2_000L
        private const val NETWORK_DEBOUNCE_MS = 800L
        private const val NOTIFICATION_THROTTLE_MS = 1_000L

        private const val REQ_OPEN_APP = 101
        private const val REQ_DISCONNECT = 102

        const val ACTION_START = "com.bugyuan64.telekin.action.SESSION_START"
        const val ACTION_STOP = "com.bugyuan64.telekin.action.SESSION_STOP"
        const val ACTION_DISCONNECT = "com.bugyuan64.telekin.action.SESSION_DISCONNECT"

        private val isRunning = AtomicBoolean(false)

        fun start(context: Context, onFailure: ((Throwable) -> Unit)? = null): Boolean {
            val appCtx = context.applicationContext
            val intent = Intent(appCtx, TelekinSessionService::class.java).apply {
                action = ACTION_START
            }
            return try {
                ContextCompat.startForegroundService(appCtx, intent)
                true
            } catch (t: Throwable) {
                Log.e(TAG, "Unable to start TelekinSessionService", t)
                onFailure?.invoke(t)
                false
            }
        }

        /** 重新进入前台并刷新 FGS 类型（麦克风权限/开关变化后调用）。 */
        fun refresh(context: Context) {
            if (!isRunning.get()) return
            val appCtx = context.applicationContext
            val intent = Intent(appCtx, TelekinSessionService::class.java).apply {
                action = ACTION_START
            }
            try {
                ContextCompat.startForegroundService(appCtx, intent)
            } catch (t: Throwable) {
                Log.w(TAG, "Unable to refresh TelekinSessionService", t)
            }
        }

        fun stop(context: Context) {
            if (!isRunning.get()) return
            val appCtx = context.applicationContext
            try {
                appCtx.stopService(Intent(appCtx, TelekinSessionService::class.java))
            } catch (t: Throwable) {
                Log.w(TAG, "Unable to stop TelekinSessionService", t)
            }
        }
    }
}
