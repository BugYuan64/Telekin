package com.bugyuan64.telekin.data

import android.content.Context
import android.content.SharedPreferences
import com.bugyuan64.telekin.BuildConfig
import com.bugyuan64.telekin.input.KeyMappingModel
import com.bugyuan64.telekin.input.KeyMappingProfile
import com.bugyuan64.telekin.input.MacroEngine
import com.bugyuan64.telekin.input.NamedRemoteShortcut
import com.bugyuan64.telekin.media.MobileNetworkKind
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.media.QualityTier
import com.bugyuan64.telekin.media.StreamChromaPreference
import com.bugyuan64.telekin.media.StreamCodecPreference
import com.bugyuan64.telekin.media.StreamColorDepthPreference
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject
import java.net.URI
import java.net.URISyntaxException
import java.util.Locale

/**
 * Supported mobile touch control modes for Telekin Android.
 *
 * Intentionally restricted to [IMMERSIVE] and [TRACKPAD]; legacy desktop/tablet modes
 * (`"direct"`, `"tablet_touch"`) are migrated cleanly to [TRACKPAD].
 */
enum class MobileTouchMode(val persistedValue: String) {
    IMMERSIVE("immersive"),
    TRACKPAD("trackpad");

    companion object {
        fun fromPersisted(raw: String?): MobileTouchMode {
            return when (raw?.trim()?.lowercase(Locale.ROOT)) {
                "immersive" -> IMMERSIVE
                "trackpad" -> TRACKPAD
                else -> TRACKPAD
            }
        }
    }
}

/**
 * Single on-screen virtual key binding persisted in [PrefsStore].
 */
data class KeymapItem(
    val id: String,
    val label: String,
    val keyCode: String,
    val xFrac: Float,
    val yFrac: Float,
    val sizeDp: Float,
) {
    fun clamped(): KeymapItem = copy(
        xFrac = if (xFrac.isFinite()) xFrac.coerceIn(0.04f, 0.96f) else 0.5f,
        yFrac = if (yFrac.isFinite()) yFrac.coerceIn(0.04f, 0.96f) else 0.5f,
        sizeDp = if (sizeDp.isFinite()) sizeDp.coerceIn(36f, 120f) else 52f,
    )

    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("label", label)
        put("keyCode", keyCode)
        put("xFrac", xFrac.toDouble())
        put("yFrac", yFrac.toDouble())
        put("sizeDp", sizeDp.toDouble())
    }

    companion object {
        fun fromJson(obj: JSONObject): KeymapItem? {
            val id = obj.optString("id", "").trim()
            val label = obj.optString("label", "").trim()
            val keyCode = obj.optString("keyCode", "").trim()
            if (id.isEmpty() || label.isEmpty() || keyCode.isEmpty()) return null
            val xFrac = obj.optDouble("xFrac", Double.NaN).toFloat()
            val yFrac = obj.optDouble("yFrac", Double.NaN).toFloat()
            val sizeDp = obj.optDouble("sizeDp", 52.0).toFloat()
            if (!xFrac.isFinite() || !yFrac.isFinite() || !sizeDp.isFinite()) return null
            return KeymapItem(
                id = id,
                label = label,
                keyCode = keyCode,
                xFrac = xFrac,
                yFrac = yFrac,
                sizeDp = sizeDp,
            ).clamped()
        }
    }
}

enum class KeymapPreset(val id: String, val label: String) {
    GAMING("gaming", "游戏预设"),
    OFFICE("office", "办公预设"),
}

/**
 * Built-in landscape-friendly virtual keymap presets.
 */
object KeymapPresets {
    fun gaming(): List<KeymapItem> = listOf(
        KeymapItem(id = "game-w", label = "W", keyCode = "KeyW", xFrac = 0.14f, yFrac = 0.56f, sizeDp = 50f),
        KeymapItem(id = "game-a", label = "A", keyCode = "KeyA", xFrac = 0.08f, yFrac = 0.70f, sizeDp = 50f),
        KeymapItem(id = "game-s", label = "S", keyCode = "KeyS", xFrac = 0.14f, yFrac = 0.70f, sizeDp = 50f),
        KeymapItem(id = "game-d", label = "D", keyCode = "KeyD", xFrac = 0.20f, yFrac = 0.70f, sizeDp = 50f),
        KeymapItem(id = "game-shift", label = "Shift", keyCode = "ShiftLeft", xFrac = 0.10f, yFrac = 0.38f, sizeDp = 52f),
        KeymapItem(id = "game-tab", label = "Tab", keyCode = "Tab", xFrac = 0.10f, yFrac = 0.20f, sizeDp = 46f),
        KeymapItem(id = "game-esc", label = "Esc", keyCode = "Escape", xFrac = 0.20f, yFrac = 0.20f, sizeDp = 46f),
        KeymapItem(id = "game-e", label = "E", keyCode = "KeyE", xFrac = 0.78f, yFrac = 0.52f, sizeDp = 52f),
        KeymapItem(id = "game-r", label = "R", keyCode = "KeyR", xFrac = 0.86f, yFrac = 0.42f, sizeDp = 50f),
        KeymapItem(id = "game-q", label = "Q", keyCode = "KeyQ", xFrac = 0.70f, yFrac = 0.42f, sizeDp = 50f),
        KeymapItem(id = "game-space", label = "Space", keyCode = "Space", xFrac = 0.82f, yFrac = 0.76f, sizeDp = 62f),
    )

    fun office(): List<KeymapItem> = listOf(
        KeymapItem(id = "office-esc", label = "Esc", keyCode = "Escape", xFrac = 0.10f, yFrac = 0.24f, sizeDp = 48f),
        KeymapItem(id = "office-tab", label = "Tab", keyCode = "Tab", xFrac = 0.10f, yFrac = 0.44f, sizeDp = 48f),
        KeymapItem(id = "office-ctrl", label = "Ctrl", keyCode = "ControlLeft", xFrac = 0.10f, yFrac = 0.64f, sizeDp = 52f),
        KeymapItem(id = "office-alt", label = "Alt", keyCode = "AltLeft", xFrac = 0.19f, yFrac = 0.64f, sizeDp = 50f),
        KeymapItem(id = "office-win", label = "Win", keyCode = "MetaLeft", xFrac = 0.10f, yFrac = 0.82f, sizeDp = 50f),
        KeymapItem(id = "office-bs", label = "⌫", keyCode = "Backspace", xFrac = 0.86f, yFrac = 0.42f, sizeDp = 52f),
        KeymapItem(id = "office-del", label = "Del", keyCode = "Delete", xFrac = 0.76f, yFrac = 0.42f, sizeDp = 48f),
        KeymapItem(id = "office-enter", label = "Enter", keyCode = "Enter", xFrac = 0.84f, yFrac = 0.62f, sizeDp = 56f),
        KeymapItem(id = "office-space", label = "Space", keyCode = "Space", xFrac = 0.82f, yFrac = 0.82f, sizeDp = 58f),
    )

    fun forPreset(preset: KeymapPreset): List<KeymapItem> = when (preset) {
        KeymapPreset.GAMING -> gaming()
        KeymapPreset.OFFICE -> office()
    }
}

/**
 * Validates and normalizes Telekin signaling WebSocket URLs with strict transport security.
 *
 * - Always accepts `wss://` and `https://` (normalized to `wss://<host>[:port]<path>/ws`).
 * - Rejects cleartext `ws://` and `http://` unless [allowCleartextLocalDev] is explicitly enabled
 *   AND the host is strictly one of `localhost`, `127.0.0.1`, or `10.0.2.2`.
 */
object SignalingUrlValidator {

    const val CLEARTEXT_REJECTED_ERROR =
        "出于安全要求，仅允许使用加密的 wss:// 或 https:// 服务器地址"

    private val ALLOWED_CLEARTEXT_LOCAL_HOSTS = setOf("localhost", "127.0.0.1", "10.0.2.2")

    data class ValidationResult(
        val valid: Boolean,
        val normalizedUrl: String? = null,
        val error: String? = null,
    )

    fun validate(
        raw: String,
        allowCleartextLocalDev: Boolean = false,
    ): ValidationResult {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) {
            return ValidationResult(valid = false, error = "服务器地址不能为空")
        }
        if (trimmed.any { it.isWhitespace() }) {
            return ValidationResult(valid = false, error = "服务器地址不能包含空格")
        }

        val uri = try {
            URI(trimmed)
        } catch (_: URISyntaxException) {
            return ValidationResult(valid = false, error = "服务器地址格式无效，请检查协议和主机名")
        }

        val scheme = uri.scheme?.lowercase(Locale.ROOT)
        if (scheme.isNullOrEmpty()) {
            return ValidationResult(valid = false, error = "服务器地址缺少协议头（请使用 wss:// 或 https://）")
        }
        if (scheme != "wss" && scheme != "https" && scheme != "ws" && scheme != "http") {
            return ValidationResult(
                valid = false,
                error = "不支持的协议类型「$scheme」，请使用 wss:// 或 https://",
            )
        }

        if (!uri.rawUserInfo.isNullOrEmpty()) {
            return ValidationResult(valid = false, error = "服务器地址不支持内嵌账号密码")
        }

        val host = uri.host?.trim()?.lowercase(Locale.ROOT)
        if (host.isNullOrEmpty()) {
            return ValidationResult(valid = false, error = "服务器地址缺少有效主机名")
        }

        if (uri.port == 0 || uri.port > 65535) {
            return ValidationResult(valid = false, error = "服务器端口号必须在 1..65535 范围内")
        }

        val isCleartext = scheme == "ws" || scheme == "http"
        if (isCleartext && (!allowCleartextLocalDev || host !in ALLOWED_CLEARTEXT_LOCAL_HOSTS)) {
            return ValidationResult(valid = false, error = CLEARTEXT_REJECTED_ERROR)
        }

        val normalizedScheme = if (isCleartext) "ws" else "wss"
        val rawPath = (uri.rawPath ?: "").trimEnd('/')
        val normalizedPath = when {
            rawPath.isEmpty() -> "/ws"
            rawPath == "/ws" || rawPath.endsWith("/ws") -> rawPath
            else -> "$rawPath/ws"
        }
        val portPart = if (uri.port > 0) ":${uri.port}" else ""
        val queryPart = if (!uri.rawQuery.isNullOrEmpty()) "?${uri.rawQuery}" else ""

        return ValidationResult(
            valid = true,
            normalizedUrl = "$normalizedScheme://$host$portPart$normalizedPath$queryPart",
        )
    }
}

/**
 * Immutable snapshot of persisted user preferences for reactive Compose UI binding.
 */
data class PrefsSnapshot(
    val signalingWsUrl: String,
    val darkTheme: Boolean,
    val touchMode: MobileTouchMode,
    val defaultFps: Int,
    val defaultBitrateKbps: Int,
    val defaultMaxWidth: Int,
    val qualityTier: QualityTier = QualityTier.HD,
    val customBitrateKbps: Int? = null,
    val customMaxWidth: Int? = null,
    val allowHighFps: Boolean = false,
    val streamConfigVersion: Int = QualityMath.SCHEMA_VERSION,
    val streamConfigCustomized: Boolean = false,
    val streamConfigMigrationNotice: String? = null,
    val pointerSensitivity: Float,
    val wheelSpeed: Float,
    val naturalScroll: Boolean,
    val adaptivePointerCurve: Boolean,
    val inertialScroll: Boolean,
    val hapticFeedback: Boolean,
    val audioEnabled: Boolean,
    val voiceAec: Boolean,
    val favoriteHostIds: Set<String>,
    val recentHostIds: List<String>,
    val keymapItems: List<KeymapItem>,
    val defaultCodec: StreamCodecPreference = StreamCodecPreference.H264,
    val defaultChroma: StreamChromaPreference = StreamChromaPreference.YUV420,
    val defaultColorDepth: StreamColorDepthPreference = StreamColorDepthPreference.BIT8,
    val namedShortcuts: List<NamedRemoteShortcut> = MacroEngine.createDefaultNamedShortcuts(),
    val keyMappingProfiles: List<KeyMappingProfile> = KeyMappingModel.createDefaultProfiles(),
    val activeKeyMappingProfileId: String = PrefsStore.DEFAULT_KEY_MAPPING_PROFILE_ID,
    val keyMappingOpacity: Float = KeyMappingModel.DEFAULT_OPACITY,
)

/**
 * Persists app settings, mobile streaming defaults, input feel preferences,
 * host favorites/recents, and JSON-serialized virtual keymap bindings.
 */
class PrefsStore(context: Context) {

    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    private val _state: MutableStateFlow<PrefsSnapshot>
    val state: StateFlow<PrefsSnapshot>

    init {
        migrateStreamConfigIfNeeded()
        _state = MutableStateFlow(readSnapshot())
        state = _state.asStateFlow()
    }

    var signalingWsUrl: String
        get() = prefs.getString(KEY_SIGNALING_WS_URL, null)
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: BuildConfig.DEFAULT_SIGNALING_WS_URL
        set(value) {
            val normalized = value.trim().ifEmpty { BuildConfig.DEFAULT_SIGNALING_WS_URL }
            prefs.edit().putString(KEY_SIGNALING_WS_URL, normalized).apply()
            publish()
        }

    var darkTheme: Boolean
        get() = prefs.getBoolean(KEY_DARK_THEME, DEFAULT_DARK_THEME)
        set(value) {
            prefs.edit().putBoolean(KEY_DARK_THEME, value).apply()
            publish()
        }

    var touchMode: MobileTouchMode
        get() = MobileTouchMode.fromPersisted(prefs.getString(KEY_TOUCH_MODE, null))
        set(value) {
            prefs.edit().putString(KEY_TOUCH_MODE, value.persistedValue).apply()
            publish()
        }

    val qualityTier: QualityTier
        get() = QualityTier.fromPersisted(prefs.getString(KEY_QUALITY_TIER, null))

    var defaultFps: Int
        get() = prefs.getInt(KEY_DEFAULT_FPS, DEFAULT_FPS).coerceIn(QualityMath.FPS_MIN, QualityMath.HIGH_FPS_MAX)
        set(value) { setStreamFps(value) }

    val customBitrateKbps: Int?
        get() = if (prefs.contains(KEY_CUSTOM_BITRATE_KBPS)) {
            prefs.getInt(KEY_CUSTOM_BITRATE_KBPS, 0).coerceIn(
                QualityMath.BITRATE_MIN_KBPS,
                QualityMath.BITRATE_MAX_KBPS,
            )
        } else {
            null
        }

    val customMaxWidth: Int?
        get() = if (prefs.contains(KEY_CUSTOM_MAX_WIDTH)) {
            sanitizeMaxWidth(prefs.getInt(KEY_CUSTOM_MAX_WIDTH, 0))
        } else {
            null
        }

    val allowHighFps: Boolean
        get() = prefs.getBoolean(KEY_ALLOW_HIGH_FPS, false)

    var streamConfigVersion: Int
        get() = prefs.getInt(KEY_STREAM_CONFIG_VERSION, 1)
        set(value) {
            prefs.edit().putInt(KEY_STREAM_CONFIG_VERSION, value).apply()
            publish()
        }

    var streamConfigCustomized: Boolean
        get() = prefs.getBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, false)
        set(value) {
            prefs.edit().putBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, value).apply()
            publish()
        }

    var streamConfigMigrationNotice: String?
        get() = prefs.getString(KEY_STREAM_MIGRATION_NOTICE, null)
        set(value) {
            prefs.edit().apply {
                if (value == null) remove(KEY_STREAM_MIGRATION_NOTICE) else putString(KEY_STREAM_MIGRATION_NOTICE, value)
            }.apply()
            publish()
        }

    /** Computed auto-scaled default bitrate; kept as a synchronized property for legacy callers. */
    var defaultBitrateKbps: Int
        get() = QualityMath.effectiveBitrateKbps(qualityTier, defaultFps, customBitrateKbps)
        set(value) { setCustomBitrateKbps(value.coerceIn(QualityMath.BITRATE_MIN_KBPS, QualityMath.BITRATE_MAX_KBPS)) }

    /** Computed tier width (or explicit custom width); kept as a synchronized property for legacy callers. */
    var defaultMaxWidth: Int
        get() = customMaxWidth ?: qualityTier.maxWidth
        set(value) { setCustomMaxWidth(sanitizeMaxWidth(value)) }

    fun setQualityTier(tier: QualityTier) {
        prefs.edit().putString(KEY_QUALITY_TIER, tier.id).apply()
        publish()
    }

    fun setStreamFps(fps: Int) {
        val clamped = fps.coerceIn(QualityMath.FPS_MIN, QualityMath.HIGH_FPS_MAX)
        prefs.edit().putInt(KEY_DEFAULT_FPS, clamped).apply()
        publish()
    }

    fun setCustomBitrateKbps(kbps: Int?) {
        prefs.edit().apply {
            if (kbps == null) remove(KEY_CUSTOM_BITRATE_KBPS) else putInt(
                KEY_CUSTOM_BITRATE_KBPS,
                kbps.coerceIn(QualityMath.BITRATE_MIN_KBPS, QualityMath.BITRATE_MAX_KBPS),
            )
        }.apply()
        publish()
    }

    fun setCustomMaxWidth(width: Int?) {
        prefs.edit().apply {
            if (width == null) remove(KEY_CUSTOM_MAX_WIDTH) else putInt(KEY_CUSTOM_MAX_WIDTH, sanitizeMaxWidth(width))
        }.apply()
        publish()
    }

    fun setAllowHighFps(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_ALLOW_HIGH_FPS, enabled).apply()
        publish()
    }

    /** Mark the current stream config as user-customized; defaults no longer auto-follow network changes. */
    fun markStreamConfigCustomized(customized: Boolean = true) {
        prefs.edit().putBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, customized).apply()
        publish()
    }

    fun applyNetworkDefaultFpsIfUncustomized(networkKind: MobileNetworkKind) {
        if (streamConfigCustomized) return
        val target = QualityMath.defaultFpsForNetwork(networkKind)
        if (defaultFps != target) {
            prefs.edit().putInt(KEY_DEFAULT_FPS, target).apply()
            publish()
        }
    }

    fun dismissStreamMigrationNotice() {
        prefs.edit().remove(KEY_STREAM_MIGRATION_NOTICE).apply()
        publish()
    }

    private fun migrateStreamConfigIfNeeded() {
        val currentVersion = prefs.getInt(KEY_STREAM_CONFIG_VERSION, 1)
        if (currentVersion >= QualityMath.SCHEMA_VERSION) return

        val hasLegacyStreamKeys = prefs.contains(KEY_DEFAULT_FPS) ||
            prefs.contains(KEY_DEFAULT_BITRATE_KBPS) ||
            prefs.contains(KEY_DEFAULT_MAX_WIDTH) ||
            prefs.contains(KEY_QUALITY_TIER)
        if (!hasLegacyStreamKeys) {
            // Fresh install: seed v2 defaults cleanly without marking as customized.
            prefs.edit()
                .putString(KEY_QUALITY_TIER, QualityTier.HD.id)
                .putInt(KEY_DEFAULT_FPS, DEFAULT_FPS)
                .remove(KEY_CUSTOM_BITRATE_KBPS)
                .remove(KEY_CUSTOM_MAX_WIDTH)
                .putBoolean(KEY_ALLOW_HIGH_FPS, false)
                .putBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, false)
                .putInt(KEY_STREAM_CONFIG_VERSION, QualityMath.SCHEMA_VERSION)
                .remove(KEY_STREAM_MIGRATION_NOTICE)
                .apply()
            return
        }

        val snapshot = QualityMath.StreamPrefsV1Snapshot(
            fps = prefs.getInt(KEY_DEFAULT_FPS, LEGACY_V1_DEFAULT_FPS),
            bitrateKbps = prefs.getInt(KEY_DEFAULT_BITRATE_KBPS, LEGACY_V1_DEFAULT_BITRATE_KBPS),
            maxWidth = prefs.getInt(KEY_DEFAULT_MAX_WIDTH, LEGACY_V1_DEFAULT_MAX_WIDTH),
            schemaVersion = currentVersion,
            customized = if (prefs.contains(KEY_STREAM_CONFIG_CUSTOMIZED)) {
                prefs.getBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, false)
            } else {
                null
            },
        )
        val migrated = QualityMath.migrateStreamPrefsV1ToV2(snapshot, MobileNetworkKind.UNKNOWN)
        prefs.edit().apply {
            putString(KEY_QUALITY_TIER, migrated.tier.id)
            putInt(KEY_DEFAULT_FPS, migrated.fps)
            if (migrated.customBitrateKbps != null) putInt(KEY_CUSTOM_BITRATE_KBPS, migrated.customBitrateKbps) else remove(KEY_CUSTOM_BITRATE_KBPS)
            if (migrated.customMaxWidth != null) putInt(KEY_CUSTOM_MAX_WIDTH, migrated.customMaxWidth) else remove(KEY_CUSTOM_MAX_WIDTH)
            putBoolean(KEY_ALLOW_HIGH_FPS, migrated.allowHighFps)
            putBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, migrated.customized)
            putInt(KEY_STREAM_CONFIG_VERSION, QualityMath.SCHEMA_VERSION)
            if (migrated.notice != null) putString(KEY_STREAM_MIGRATION_NOTICE, migrated.notice) else remove(KEY_STREAM_MIGRATION_NOTICE)
        }.apply()
    }

    var pointerSensitivity: Float
        get() = prefs.getFloat(KEY_POINTER_SENSITIVITY, DEFAULT_POINTER_SENSITIVITY)
            .takeIf { it.isFinite() }
            ?.coerceIn(0.25f, 3.0f)
            ?: DEFAULT_POINTER_SENSITIVITY
        set(value) {
            val safe = if (value.isFinite()) value.coerceIn(0.25f, 3.0f) else DEFAULT_POINTER_SENSITIVITY
            prefs.edit().putFloat(KEY_POINTER_SENSITIVITY, safe).apply()
            publish()
        }

    var wheelSpeed: Float
        get() = prefs.getFloat(KEY_WHEEL_SPEED, DEFAULT_WHEEL_SPEED)
            .takeIf { it.isFinite() }
            ?.coerceIn(0.25f, 3.0f)
            ?: DEFAULT_WHEEL_SPEED
        set(value) {
            val safe = if (value.isFinite()) value.coerceIn(0.25f, 3.0f) else DEFAULT_WHEEL_SPEED
            prefs.edit().putFloat(KEY_WHEEL_SPEED, safe).apply()
            publish()
        }

    var naturalScroll: Boolean
        get() = prefs.getBoolean(KEY_NATURAL_SCROLL, DEFAULT_NATURAL_SCROLL)
        set(value) {
            prefs.edit().putBoolean(KEY_NATURAL_SCROLL, value).apply()
            publish()
        }

    var adaptivePointerCurve: Boolean
        get() = prefs.getBoolean(KEY_ADAPTIVE_POINTER_CURVE, DEFAULT_ADAPTIVE_POINTER_CURVE)
        set(value) {
            prefs.edit().putBoolean(KEY_ADAPTIVE_POINTER_CURVE, value).apply()
            publish()
        }

    var inertialScroll: Boolean
        get() = prefs.getBoolean(KEY_INERTIAL_SCROLL, DEFAULT_INERTIAL_SCROLL)
        set(value) {
            prefs.edit().putBoolean(KEY_INERTIAL_SCROLL, value).apply()
            publish()
        }

    var hapticFeedback: Boolean
        get() = prefs.getBoolean(KEY_HAPTIC_FEEDBACK, DEFAULT_HAPTIC_FEEDBACK)
        set(value) {
            prefs.edit().putBoolean(KEY_HAPTIC_FEEDBACK, value).apply()
            publish()
        }

    var audioEnabled: Boolean
        get() = prefs.getBoolean(KEY_AUDIO_ENABLED, DEFAULT_AUDIO_ENABLED)
        set(value) {
            prefs.edit().putBoolean(KEY_AUDIO_ENABLED, value).apply()
            publish()
        }

    var voiceAec: Boolean
        get() = prefs.getBoolean(KEY_VOICE_AEC, DEFAULT_VOICE_AEC)
        set(value) {
            prefs.edit().putBoolean(KEY_VOICE_AEC, value).apply()
            publish()
        }

    var favoriteHostIds: Set<String>
        get() = (prefs.getStringSet(KEY_FAVORITE_HOST_IDS, emptySet()) ?: emptySet())
            .asSequence()
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .toSet()
        set(value) {
            val clean = value.asSequence().map { it.trim() }.filter { it.isNotEmpty() }.toSet()
            prefs.edit().putStringSet(KEY_FAVORITE_HOST_IDS, clean).apply()
            publish()
        }

    var recentHostIds: List<String>
        get() = decodeStringList(prefs.getString(KEY_RECENT_HOST_IDS, null))
        set(value) {
            val clean = value.asSequence()
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .distinct()
                .take(MAX_RECENT_HOSTS)
                .toList()
            prefs.edit().putString(KEY_RECENT_HOST_IDS, encodeStringList(clean)).apply()
            publish()
        }

    var keymapItems: List<KeymapItem>
        get() = decodeKeymapItems(prefs.getString(KEY_KEYMAP_ITEMS, null)) ?: KeymapPresets.gaming()
        set(value) {
            val clean = value.map { it.clamped() }
            prefs.edit().putString(KEY_KEYMAP_ITEMS, encodeKeymapItems(clean)).apply()
            publish()
        }

    var defaultCodec: StreamCodecPreference
        get() = StreamCodecPreference.fromPersisted(prefs.getString(KEY_DEFAULT_CODEC, null))
        set(value) {
            prefs.edit().putString(KEY_DEFAULT_CODEC, value.persistedValue).apply()
            publish()
        }

    var defaultChroma: StreamChromaPreference
        get() = StreamChromaPreference.fromPersisted(prefs.getString(KEY_DEFAULT_CHROMA, null))
        set(value) {
            prefs.edit().putString(KEY_DEFAULT_CHROMA, value.persistedValue).apply()
            publish()
        }

    var defaultColorDepth: StreamColorDepthPreference
        get() = StreamColorDepthPreference.fromPersisted(prefs.getString(KEY_DEFAULT_COLOR_DEPTH, null))
        set(value) {
            prefs.edit().putString(KEY_DEFAULT_COLOR_DEPTH, value.persistedValue).apply()
            publish()
        }

    var namedShortcuts: List<NamedRemoteShortcut>
        get() = MacroEngine.decodeNamedShortcutsJson(prefs.getString(KEY_NAMED_SHORTCUTS, null))
            ?: MacroEngine.createDefaultNamedShortcuts()
        set(value) {
            prefs.edit()
                .putString(KEY_NAMED_SHORTCUTS, MacroEngine.encodeNamedShortcutsJson(value))
                .apply()
            publish()
        }

    var keyMappingProfiles: List<KeyMappingProfile>
        get() {
            val persisted = KeyMappingModel.decodeProfilesJson(
                prefs.getString(KEY_KEY_MAPPING_PROFILES, null),
            )
            if (persisted != null) return persisted

            val defaults = KeyMappingModel.createDefaultProfiles()
            val legacy = decodeKeymapItems(prefs.getString(KEY_KEYMAP_ITEMS, null))
            if (legacy != null &&
                legacy.isNotEmpty() &&
                legacy != KeymapPresets.gaming() &&
                legacy != KeymapPresets.office()
            ) {
                val migrated = KeyMappingModel.migrateLegacyKeymapItems(legacy)
                if (migrated.controls.isNotEmpty()) {
                    return defaults + migrated
                }
            }
            return defaults
        }
        set(value) {
            prefs.edit()
                .putString(KEY_KEY_MAPPING_PROFILES, KeyMappingModel.encodeProfilesJson(value))
                .apply()
            publish()
        }

    var activeKeyMappingProfileId: String
        get() = prefs.getString(KEY_ACTIVE_KEY_MAPPING_PROFILE_ID, null)
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: DEFAULT_KEY_MAPPING_PROFILE_ID
        set(value) {
            val normalized = value.trim().ifEmpty { DEFAULT_KEY_MAPPING_PROFILE_ID }
            prefs.edit().putString(KEY_ACTIVE_KEY_MAPPING_PROFILE_ID, normalized).apply()
            publish()
        }

    var keyMappingOpacity: Float
        get() = prefs.getFloat(KEY_KEY_MAPPING_OPACITY, DEFAULT_KEY_MAPPING_OPACITY)
            .takeIf { it.isFinite() }
            ?.coerceIn(KeyMappingModel.MIN_OPACITY, KeyMappingModel.MAX_OPACITY)
            ?: DEFAULT_KEY_MAPPING_OPACITY
        set(value) {
            val safe = if (value.isFinite()) {
                value.coerceIn(KeyMappingModel.MIN_OPACITY, KeyMappingModel.MAX_OPACITY)
            } else {
                DEFAULT_KEY_MAPPING_OPACITY
            }
            prefs.edit().putFloat(KEY_KEY_MAPPING_OPACITY, safe).apply()
            publish()
        }

    fun toggleFavoriteHost(hostId: String): Set<String> {
        val id = hostId.trim()
        if (id.isEmpty()) return favoriteHostIds
        val updated = favoriteHostIds.toMutableSet()
        if (!updated.add(id)) {
            updated.remove(id)
        }
        favoriteHostIds = updated
        return updated
    }

    fun recordRecentHost(hostId: String): List<String> {
        val id = hostId.trim()
        if (id.isEmpty()) return recentHostIds
        val updated = buildList {
            add(id)
            for (existing in recentHostIds) {
                if (existing != id && size < MAX_RECENT_HOSTS) {
                    add(existing)
                }
            }
        }
        recentHostIds = updated
        return updated
    }

    fun applyKeymapPreset(preset: KeymapPreset): List<KeymapItem> {
        val items = KeymapPresets.forPreset(preset)
        keymapItems = items
        return items
    }

    fun upsertNamedShortcut(draft: NamedRemoteShortcut): Result<List<NamedRemoteShortcut>> {
        val result = MacroEngine.upsertNamedShortcut(namedShortcuts, draft)
        result.onSuccess { updated ->
            namedShortcuts = updated
        }
        return result
    }

    fun deleteNamedShortcut(id: String): List<NamedRemoteShortcut> {
        val updated = MacroEngine.deleteNamedShortcut(namedShortcuts, id)
        namedShortcuts = updated
        return updated
    }

    fun restoreDefaultNamedShortcuts(): List<NamedRemoteShortcut> {
        val defaults = MacroEngine.createDefaultNamedShortcuts()
        namedShortcuts = defaults
        return defaults
    }

    fun updateKeyMappingProfile(profile: KeyMappingProfile): List<KeyMappingProfile> {
        val sanitized = KeyMappingModel.sanitizeProfile(profile) ?: return keyMappingProfiles
        val current = keyMappingProfiles
        val existingIndex = current.indexOfFirst { it.id == sanitized.id }
        val updated = if (existingIndex >= 0) {
            current.mapIndexed { idx, existing ->
                if (idx == existingIndex) sanitized else existing
            }
        } else {
            current + sanitized
        }
        keyMappingProfiles = updated
        return updated
    }

    fun restoreDefaultKeyMappingProfiles(): List<KeyMappingProfile> {
        val defaults = KeyMappingModel.createDefaultProfiles()
        keyMappingProfiles = defaults
        activeKeyMappingProfileId = DEFAULT_KEY_MAPPING_PROFILE_ID
        return defaults
    }

    fun importKeyMappingProfile(rawJson: String): Result<KeyMappingProfile> {
        val imported = KeyMappingModel.importProfileJson(rawJson)
        imported.onSuccess { profile ->
            updateKeyMappingProfile(profile)
            activeKeyMappingProfileId = profile.id
        }
        return imported
    }

    fun activeKeyMappingProfile(): KeyMappingProfile {
        val profiles = keyMappingProfiles
        val activeId = activeKeyMappingProfileId
        return profiles.firstOrNull { it.id == activeId }
            ?: profiles.firstOrNull()
            ?: KeyMappingModel.createDefaultProfiles().first()
    }

    private fun readSnapshot(): PrefsSnapshot = PrefsSnapshot(
        signalingWsUrl = signalingWsUrl,
        darkTheme = darkTheme,
        touchMode = touchMode,
        defaultFps = defaultFps,
        defaultBitrateKbps = defaultBitrateKbps,
        defaultMaxWidth = defaultMaxWidth,
        qualityTier = qualityTier,
        customBitrateKbps = customBitrateKbps,
        customMaxWidth = customMaxWidth,
        allowHighFps = allowHighFps,
        streamConfigVersion = streamConfigVersion,
        streamConfigCustomized = streamConfigCustomized,
        streamConfigMigrationNotice = streamConfigMigrationNotice,
        pointerSensitivity = pointerSensitivity,
        wheelSpeed = wheelSpeed,
        naturalScroll = naturalScroll,
        adaptivePointerCurve = adaptivePointerCurve,
        inertialScroll = inertialScroll,
        hapticFeedback = hapticFeedback,
        audioEnabled = audioEnabled,
        voiceAec = voiceAec,
        favoriteHostIds = favoriteHostIds,
        recentHostIds = recentHostIds,
        keymapItems = keymapItems,
        defaultCodec = defaultCodec,
        defaultChroma = defaultChroma,
        defaultColorDepth = defaultColorDepth,
        namedShortcuts = namedShortcuts,
        keyMappingProfiles = keyMappingProfiles,
        activeKeyMappingProfileId = activeKeyMappingProfileId,
        keyMappingOpacity = keyMappingOpacity,
    )

    private fun publish() {
        _state.value = readSnapshot()
    }

    private fun sanitizeMaxWidth(value: Int): Int {
        if (value <= 0) return 0
        return value.coerceIn(640, 3840)
    }

    private fun encodeStringList(items: List<String>): String {
        val array = JSONArray()
        for (item in items) {
            array.put(item)
        }
        return array.toString()
    }

    private fun decodeStringList(raw: String?): List<String> {
        if (raw.isNullOrBlank()) return emptyList()
        return try {
            val array = JSONArray(raw)
            buildList {
                for (i in 0 until array.length()) {
                    val value = array.optString(i, "").trim()
                    if (value.isNotEmpty() && value !in this) {
                        add(value)
                    }
                    if (size >= MAX_RECENT_HOSTS) break
                }
            }
        } catch (_: Exception) {
            emptyList()
        }
    }

    private fun encodeKeymapItems(items: List<KeymapItem>): String {
        val array = JSONArray()
        for (item in items) {
            array.put(item.toJson())
        }
        return array.toString()
    }

    private fun decodeKeymapItems(raw: String?): List<KeymapItem>? {
        if (raw.isNullOrBlank()) return null
        return try {
            val array = JSONArray(raw)
            val result = ArrayList<KeymapItem>(array.length())
            val seenIds = HashSet<String>(array.length())
            for (i in 0 until array.length()) {
                val obj = array.optJSONObject(i) ?: continue
                val parsed = KeymapItem.fromJson(obj) ?: continue
                if (seenIds.add(parsed.id)) {
                    result.add(parsed)
                }
            }
            result
        } catch (_: Exception) {
            null
        }
    }

    companion object {
        private const val PREFS_NAME = "telekin_prefs"
        private const val MAX_RECENT_HOSTS = 16

        const val DEFAULT_DARK_THEME = true
        const val DEFAULT_FPS = 60
        const val DEFAULT_BITRATE_KBPS = 7300
        const val DEFAULT_MAX_WIDTH = 1920
        private const val LEGACY_V1_DEFAULT_FPS = 60
        private const val LEGACY_V1_DEFAULT_BITRATE_KBPS = 3000
        private const val LEGACY_V1_DEFAULT_MAX_WIDTH = 1280
        const val DEFAULT_POINTER_SENSITIVITY = 1.0f
        const val DEFAULT_WHEEL_SPEED = 1.0f
        const val DEFAULT_NATURAL_SCROLL = false
        const val DEFAULT_ADAPTIVE_POINTER_CURVE = true
        const val DEFAULT_INERTIAL_SCROLL = true
        const val DEFAULT_HAPTIC_FEEDBACK = true
        const val DEFAULT_AUDIO_ENABLED = true
        const val DEFAULT_VOICE_AEC = false
        const val DEFAULT_KEY_MAPPING_PROFILE_ID = "preset-fps-action"
        const val DEFAULT_KEY_MAPPING_OPACITY = KeyMappingModel.DEFAULT_OPACITY

        private const val KEY_SIGNALING_WS_URL = "signaling_ws_url"
        private const val KEY_DARK_THEME = "dark_theme"
        private const val KEY_TOUCH_MODE = "touch_mode"
        private const val KEY_DEFAULT_FPS = "default_fps"
        private const val KEY_DEFAULT_BITRATE_KBPS = "default_bitrate_kbps"
        private const val KEY_DEFAULT_MAX_WIDTH = "default_max_width"
        private const val KEY_QUALITY_TIER = "quality_tier"
        private const val KEY_CUSTOM_BITRATE_KBPS = "custom_bitrate_kbps"
        private const val KEY_CUSTOM_MAX_WIDTH = "custom_max_width"
        private const val KEY_ALLOW_HIGH_FPS = "allow_high_fps"
        private const val KEY_STREAM_CONFIG_VERSION = "stream_config_version"
        private const val KEY_STREAM_CONFIG_CUSTOMIZED = "stream_config_customized"
        private const val KEY_STREAM_MIGRATION_NOTICE = "stream_config_migration_notice"
        private const val KEY_POINTER_SENSITIVITY = "pointer_sensitivity"
        private const val KEY_WHEEL_SPEED = "wheel_speed"
        private const val KEY_NATURAL_SCROLL = "natural_scroll"
        private const val KEY_ADAPTIVE_POINTER_CURVE = "adaptive_pointer_curve"
        private const val KEY_INERTIAL_SCROLL = "inertial_scroll"
        private const val KEY_HAPTIC_FEEDBACK = "haptic_feedback"
        private const val KEY_AUDIO_ENABLED = "audio_enabled"
        private const val KEY_VOICE_AEC = "voice_aec"
        private const val KEY_FAVORITE_HOST_IDS = "favorite_host_ids"
        private const val KEY_RECENT_HOST_IDS = "recent_host_ids"
        private const val KEY_KEYMAP_ITEMS = "keymap_items"
        private const val KEY_DEFAULT_CODEC = "default_codec"
        private const val KEY_DEFAULT_CHROMA = "default_chroma"
        private const val KEY_DEFAULT_COLOR_DEPTH = "default_color_depth"
        private const val KEY_NAMED_SHORTCUTS = "named_shortcuts_v1"
        private const val KEY_KEY_MAPPING_PROFILES = "key_mapping_profiles_v1"
        private const val KEY_ACTIVE_KEY_MAPPING_PROFILE_ID = "active_key_mapping_profile_id"
        private const val KEY_KEY_MAPPING_OPACITY = "key_mapping_opacity"
    }
}
