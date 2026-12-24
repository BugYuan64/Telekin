package com.bugyuan64.telekin.data

import android.content.Context
import android.content.SharedPreferences
import com.bugyuan64.telekin.media.MobileNetworkKind
import com.bugyuan64.telekin.media.QualityMath
import com.bugyuan64.telekin.media.QualityTier
import com.bugyuan64.telekin.media.StreamChromaPreference
import com.bugyuan64.telekin.media.StreamCodecPreference
import com.bugyuan64.telekin.media.StreamColorDepthPreference
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.util.Locale

/** 触控交互模式：沉浸直点 / 触控板。 */
enum class MobileTouchMode(val persistedValue: String) {
    IMMERSIVE("immersive"),
    TRACKPAD("trackpad");

    companion object {
        fun fromPersisted(raw: String?): MobileTouchMode = when (raw?.trim()?.lowercase(Locale.ROOT)) {
            "immersive" -> IMMERSIVE
            else -> TRACKPAD
        }
    }
}

/** 持久化偏好快照（无账号、无服务器地址；信令地址随二维码绑定保存）。 */
data class PrefsSnapshot(
    val darkTheme: Boolean,
    val touchMode: MobileTouchMode,
    val defaultFps: Int,
    val defaultBitrateKbps: Int,
    val defaultMaxWidth: Int,
    val qualityTier: QualityTier = QualityTier.HD,
    val customBitrateKbps: Int? = null,
    val customMaxWidth: Int? = null,
    val allowHighFps: Boolean = false,
    val streamConfigCustomized: Boolean = false,
    val streamConfigMigrationNotice: String? = null,
    val defaultCodec: StreamCodecPreference = StreamCodecPreference.H264,
    val defaultChroma: StreamChromaPreference = StreamChromaPreference.YUV420,
    val defaultColorDepth: StreamColorDepthPreference = StreamColorDepthPreference.BIT8,
    /** 实验性 10-bit HDR10：关闭后强制 SDR，避免部分设备黑屏/偏色。 */
    val experimentalHdr10Enabled: Boolean = true,
    val voiceAec: Boolean = false,
    /** 麦克风上行：把手机麦克风 16kHz 单声道 PCM 实时发送到 Windows 被控端播放。 */
    val micUplinkEnabled: Boolean = false,
    val pointerSensitivity: Float,
    val wheelSpeed: Float,
    val naturalScroll: Boolean,
    val adaptivePointerCurve: Boolean,
    val inertialScroll: Boolean,
    val hapticFeedback: Boolean,
    val audioEnabled: Boolean,
    /** 全屏串流时主动提高屏幕亮度，避免纯黑舞台触发系统自适应亮度把画面压暗。 */
    val keepScreenBright: Boolean = true,
    /** 全屏串流时的目标窗口亮度（0.3–1.0，1.0 为面板最高亮度）。 */
    val screenBrightness: Float = 0.9f,
)

/** 本地偏好存储：画质档位/帧率/码率/分辨率、触控手感、主题与音频开关。 */
class PrefsStore(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    private val _state: MutableStateFlow<PrefsSnapshot>
    val state: StateFlow<PrefsSnapshot>

    init {
        _state = MutableStateFlow(readSnapshot())
        state = _state.asStateFlow()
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
        get() = prefs.getInt(KEY_DEFAULT_FPS, DEFAULT_FPS)
            .coerceIn(QualityMath.FPS_MIN, QualityMath.HIGH_FPS_MAX)
        set(value) { setStreamFps(value) }

    val customBitrateKbps: Int?
        get() = if (prefs.contains(KEY_CUSTOM_BITRATE_KBPS)) {
            prefs.getInt(KEY_CUSTOM_BITRATE_KBPS, 0)
                .coerceIn(QualityMath.BITRATE_MIN_KBPS, QualityMath.BITRATE_MAX_KBPS)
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

    val streamConfigMigrationNotice: String?
        get() = prefs.getString(KEY_STREAM_MIGRATION_NOTICE, null)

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

    var experimentalHdr10Enabled: Boolean
        get() = prefs.getBoolean(KEY_EXPERIMENTAL_HDR10, true)
        set(value) {
            prefs.edit().putBoolean(KEY_EXPERIMENTAL_HDR10, value).apply()
            publish()
        }

    var voiceAec: Boolean
        get() = prefs.getBoolean(KEY_VOICE_AEC, false)
        set(value) {
            prefs.edit().putBoolean(KEY_VOICE_AEC, value).apply()
            publish()
        }

    var micUplinkEnabled: Boolean
        get() = prefs.getBoolean(KEY_MIC_UPLINK, false)
        set(value) {
            prefs.edit().putBoolean(KEY_MIC_UPLINK, value).apply()
            publish()
        }

    fun dismissStreamMigrationNotice() {
        prefs.edit().remove(KEY_STREAM_MIGRATION_NOTICE).apply()
        publish()
    }

    var streamConfigCustomized: Boolean
        get() = prefs.getBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, false)
        set(value) {
            prefs.edit().putBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, value).apply()
            publish()
        }

    val defaultBitrateKbps: Int
        get() = QualityMath.effectiveBitrateKbps(qualityTier, defaultFps, customBitrateKbps)

    val defaultMaxWidth: Int
        get() = customMaxWidth ?: qualityTier.maxWidth

    var pointerSensitivity: Float
        get() = prefs.getFloat(KEY_POINTER_SENSITIVITY, DEFAULT_POINTER_SENSITIVITY)
            .let { if (it.isFinite()) it.coerceIn(0.25f, 3.0f) else DEFAULT_POINTER_SENSITIVITY }
        set(value) {
            val safe = if (value.isFinite()) value.coerceIn(0.25f, 3.0f) else DEFAULT_POINTER_SENSITIVITY
            prefs.edit().putFloat(KEY_POINTER_SENSITIVITY, safe).apply()
            publish()
        }

    var wheelSpeed: Float
        get() = prefs.getFloat(KEY_WHEEL_SPEED, DEFAULT_WHEEL_SPEED)
            .let { if (it.isFinite()) it.coerceIn(0.25f, 3.0f) else DEFAULT_WHEEL_SPEED }
        set(value) {
            val safe = if (value.isFinite()) value.coerceIn(0.25f, 3.0f) else DEFAULT_WHEEL_SPEED
            prefs.edit().putFloat(KEY_WHEEL_SPEED, safe).apply()
            publish()
        }

    var naturalScroll: Boolean
        get() = prefs.getBoolean(KEY_NATURAL_SCROLL, false)
        set(value) {
            prefs.edit().putBoolean(KEY_NATURAL_SCROLL, value).apply()
            publish()
        }

    var adaptivePointerCurve: Boolean
        get() = prefs.getBoolean(KEY_ADAPTIVE_POINTER_CURVE, true)
        set(value) {
            prefs.edit().putBoolean(KEY_ADAPTIVE_POINTER_CURVE, value).apply()
            publish()
        }

    var inertialScroll: Boolean
        get() = prefs.getBoolean(KEY_INERTIAL_SCROLL, true)
        set(value) {
            prefs.edit().putBoolean(KEY_INERTIAL_SCROLL, value).apply()
            publish()
        }

    var hapticFeedback: Boolean
        get() = prefs.getBoolean(KEY_HAPTIC_FEEDBACK, true)
        set(value) {
            prefs.edit().putBoolean(KEY_HAPTIC_FEEDBACK, value).apply()
            publish()
        }

    var audioEnabled: Boolean
        get() = prefs.getBoolean(KEY_AUDIO_ENABLED, true)
        set(value) {
            prefs.edit().putBoolean(KEY_AUDIO_ENABLED, value).apply()
            publish()
        }

    var keepScreenBright: Boolean
        get() = prefs.getBoolean(KEY_KEEP_SCREEN_BRIGHT, true)
        set(value) {
            prefs.edit().putBoolean(KEY_KEEP_SCREEN_BRIGHT, value).apply()
            publish()
        }

    var screenBrightness: Float
        get() = prefs.getFloat(KEY_SCREEN_BRIGHTNESS, DEFAULT_SCREEN_BRIGHTNESS)
            .let { if (it.isFinite()) it.coerceIn(MIN_SCREEN_BRIGHTNESS, 1.0f) else DEFAULT_SCREEN_BRIGHTNESS }
        set(value) {
            val safe = if (value.isFinite()) {
                value.coerceIn(MIN_SCREEN_BRIGHTNESS, 1.0f)
            } else {
                DEFAULT_SCREEN_BRIGHTNESS
            }
            prefs.edit().putFloat(KEY_SCREEN_BRIGHTNESS, safe).apply()
            publish()
        }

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
            if (kbps == null) {
                remove(KEY_CUSTOM_BITRATE_KBPS)
            } else {
                putInt(
                    KEY_CUSTOM_BITRATE_KBPS,
                    kbps.coerceIn(QualityMath.BITRATE_MIN_KBPS, QualityMath.BITRATE_MAX_KBPS),
                )
            }
        }.apply()
        publish()
    }

    fun setCustomMaxWidth(width: Int?) {
        prefs.edit().apply {
            if (width == null) {
                remove(KEY_CUSTOM_MAX_WIDTH)
            } else {
                putInt(KEY_CUSTOM_MAX_WIDTH, sanitizeMaxWidth(width))
            }
        }.apply()
        publish()
    }

    fun setAllowHighFps(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_ALLOW_HIGH_FPS, enabled).apply()
        publish()
    }

    fun markStreamConfigCustomized(customized: Boolean = true) {
        prefs.edit().putBoolean(KEY_STREAM_CONFIG_CUSTOMIZED, customized).apply()
        publish()
    }

    fun applyNetworkDefaultFpsIfUncustomized(networkKind: MobileNetworkKind) {
        if (streamConfigCustomized) return
        val target = QualityMath.defaultFpsForNetwork(networkKind)
        if (defaultFps != target) {
            setStreamFps(target)
        }
    }

    private fun readSnapshot(): PrefsSnapshot = PrefsSnapshot(
        darkTheme = darkTheme,
        touchMode = touchMode,
        defaultFps = defaultFps,
        defaultBitrateKbps = defaultBitrateKbps,
        defaultMaxWidth = defaultMaxWidth,
        qualityTier = qualityTier,
        customBitrateKbps = customBitrateKbps,
        customMaxWidth = customMaxWidth,
        allowHighFps = allowHighFps,
        streamConfigCustomized = streamConfigCustomized,
        streamConfigMigrationNotice = streamConfigMigrationNotice,
        defaultCodec = defaultCodec,
        defaultChroma = defaultChroma,
        defaultColorDepth = defaultColorDepth,
        experimentalHdr10Enabled = experimentalHdr10Enabled,
        voiceAec = voiceAec,
        micUplinkEnabled = micUplinkEnabled,
        pointerSensitivity = pointerSensitivity,
        wheelSpeed = wheelSpeed,
        naturalScroll = naturalScroll,
        adaptivePointerCurve = adaptivePointerCurve,
        inertialScroll = inertialScroll,
        hapticFeedback = hapticFeedback,
        audioEnabled = audioEnabled,
        keepScreenBright = keepScreenBright,
        screenBrightness = screenBrightness,
    )

    private fun publish() {
        _state.value = readSnapshot()
    }

    private fun sanitizeMaxWidth(value: Int): Int {
        if (value <= 0) return 0
        return value.coerceIn(640, 7680)
    }

    companion object {
        private const val PREFS_NAME = "telekin_prefs"
        const val DEFAULT_DARK_THEME = false
        const val DEFAULT_FPS = 60
        const val DEFAULT_POINTER_SENSITIVITY = 1.0f
        const val DEFAULT_WHEEL_SPEED = 1.0f
        const val DEFAULT_SCREEN_BRIGHTNESS = 0.9f
        const val MIN_SCREEN_BRIGHTNESS = 0.3f

        private const val KEY_DARK_THEME = "ui.dark_theme"
        private const val KEY_TOUCH_MODE = "input.touch_mode"
        private const val KEY_QUALITY_TIER = "stream.quality_tier"
        private const val KEY_DEFAULT_FPS = "stream.default_fps"
        private const val KEY_CUSTOM_BITRATE_KBPS = "stream.custom_bitrate_kbps"
        private const val KEY_CUSTOM_MAX_WIDTH = "stream.custom_max_width"
        private const val KEY_ALLOW_HIGH_FPS = "stream.allow_high_fps"
        private const val KEY_STREAM_CONFIG_CUSTOMIZED = "stream.config_customized"
        private const val KEY_STREAM_MIGRATION_NOTICE = "stream.migration_notice"
        private const val KEY_DEFAULT_CODEC = "stream.default_codec"
        private const val KEY_DEFAULT_CHROMA = "stream.default_chroma"
        private const val KEY_DEFAULT_COLOR_DEPTH = "stream.default_color_depth"
        private const val KEY_EXPERIMENTAL_HDR10 = "stream.experimental_hdr10"
        private const val KEY_VOICE_AEC = "audio.voice_aec"
        private const val KEY_MIC_UPLINK = "audio.mic_uplink_enabled"
        private const val KEY_POINTER_SENSITIVITY = "input.pointer_sensitivity"
        private const val KEY_WHEEL_SPEED = "input.wheel_speed"
        private const val KEY_NATURAL_SCROLL = "input.natural_scroll"
        private const val KEY_ADAPTIVE_POINTER_CURVE = "input.adaptive_pointer_curve"
        private const val KEY_INERTIAL_SCROLL = "input.inertial_scroll"
        private const val KEY_HAPTIC_FEEDBACK = "input.haptic_feedback"
        private const val KEY_AUDIO_ENABLED = "audio.enabled"
        private const val KEY_KEEP_SCREEN_BRIGHT = "ui.keep_screen_bright"
        private const val KEY_SCREEN_BRIGHTNESS = "ui.screen_brightness"
    }
}
