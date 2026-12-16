package com.bugyuan64.telekin.input

import com.bugyuan64.telekin.data.KeymapItem
import java.util.Locale
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.roundToInt

/**
 * Mouse button identifier for virtual keymap button actions (wire-compatible with Web protocol).
 */
enum class KeyMappingMouseButton(val wireValue: String) {
    LEFT("left"),
    RIGHT("right"),
    MIDDLE("middle"),
    BACK("back"),
    FORWARD("forward");

    companion object {
        fun fromWire(raw: String?): KeyMappingMouseButton? {
            val normalized = raw?.trim()?.lowercase(Locale.ROOT) ?: return null
            return entries.firstOrNull { it.wireValue == normalized }
        }
    }
}

/**
 * Action bound to a virtual keymap button control.
 */
sealed class KeyMappingButtonAction {
    data class Key(
        val code: String,
        val hold: Boolean = true,
    ) : KeyMappingButtonAction()

    data class Shortcut(
        val codes: List<String>,
    ) : KeyMappingButtonAction()

    data class Mouse(
        val button: KeyMappingMouseButton,
        val hold: Boolean = true,
    ) : KeyMappingButtonAction()

    data class Macro(
        val macroId: String,
    ) : KeyMappingButtonAction()
}

/**
 * Single radial skill-wheel sector slot.
 */
data class KeyMappingWheelSlot(
    val id: String,
    val label: String,
    val codes: List<String>,
)

/**
 * Virtual on-screen input control inside a [KeyMappingProfile].
 */
sealed class KeyMappingControl {
    abstract val id: String
    abstract val label: String
    abstract val xFrac: Float
    abstract val yFrac: Float
    abstract val sizeDp: Float

    data class Button(
        override val id: String,
        override val label: String,
        override val xFrac: Float,
        override val yFrac: Float,
        override val sizeDp: Float,
        val action: KeyMappingButtonAction,
    ) : KeyMappingControl()

    data class Joystick(
        override val id: String,
        override val label: String,
        override val xFrac: Float,
        override val yFrac: Float,
        override val sizeDp: Float,
        val upCode: String,
        val downCode: String,
        val leftCode: String,
        val rightCode: String,
        val deadzone: Float = KeyMappingModel.DEFAULT_DEADZONE,
    ) : KeyMappingControl()

    data class Wheel(
        override val id: String,
        override val label: String,
        override val xFrac: Float,
        override val yFrac: Float,
        override val sizeDp: Float,
        val slots: List<KeyMappingWheelSlot>,
    ) : KeyMappingControl()
}

/**
 * Versioned virtual key-mapping profile containing buttons, joysticks, and radial skill wheels.
 */
data class KeyMappingProfile(
    val id: String,
    val name: String,
    val builtin: Boolean = false,
    val opacity: Float = KeyMappingModel.DEFAULT_OPACITY,
    val controls: List<KeyMappingControl>,
)

/**
 * Pure-Kotlin virtual joystick, radial skill wheel, and multi-profile key-mapping domain model.
 *
 * Parity port of `apps/web/src/components/remote/MobileKeyMapping.ts` using pure-Kotlin JSON
 * encoding/decoding so all schema roundtrip and import/export tests run identically on JVM and Android.
 */
object KeyMappingModel {

    const val KEY_MAPPING_SCHEMA_VERSION = 1
    const val MIN_COORD = 0.05f
    const val MAX_COORD = 0.95f
    const val MIN_SIZE_DP = 38f
    const val MAX_SIZE_DP = 180f
    const val MIN_OPACITY = 0.25f
    const val MAX_OPACITY = 0.95f
    const val DEFAULT_OPACITY = 0.72f
    const val MIN_DEADZONE = 0.05f
    const val MAX_DEADZONE = 0.60f
    const val DEFAULT_DEADZONE = 0.20f
    const val MIN_WHEEL_SLOTS = 2
    const val MAX_WHEEL_SLOTS = 8
    const val MAX_CONTROLS_PER_PROFILE = 32
    const val DEFAULT_WHEEL_CANCEL_RADIUS_PX = 24f

    private const val MAX_PROFILE_ID_LENGTH = 64
    private const val MAX_PROFILE_NAME_LENGTH = 48
    private const val MAX_CONTROL_ID_LENGTH = 64
    private const val MAX_CONTROL_LABEL_LENGTH = 24
    private const val MAX_SLOT_ID_LENGTH = 48
    private const val MAX_SLOT_LABEL_LENGTH = 16
    private const val MAX_CODE_LENGTH = 32
    private const val MAX_CODES_PER_ACTION = 6

    /** Curated list of `(displayLabel to webKeyCode)` entries for keymap layout editors. */
    val COMMON_BINDABLE_KEYS: List<Pair<String, String>> = listOf(
        "W" to "KeyW",
        "A" to "KeyA",
        "S" to "KeyS",
        "D" to "KeyD",
        "Q" to "KeyQ",
        "E" to "KeyE",
        "R" to "KeyR",
        "F" to "KeyF",
        "G" to "KeyG",
        "C" to "KeyC",
        "V" to "KeyV",
        "X" to "KeyX",
        "Z" to "KeyZ",
        "B" to "KeyB",
        "Space" to "Space",
        "Shift" to "ShiftLeft",
        "Ctrl" to "ControlLeft",
        "Alt" to "AltLeft",
        "Win" to "MetaLeft",
        "Tab" to "Tab",
        "Esc" to "Escape",
        "Enter" to "Enter",
        "Del" to "Delete",
        "Backspace" to "Backspace",
        "1" to "Digit1",
        "2" to "Digit2",
        "3" to "Digit3",
        "4" to "Digit4",
        "5" to "Digit5",
        "6" to "Digit6",
        "↑" to "ArrowUp",
        "↓" to "ArrowDown",
        "←" to "ArrowLeft",
        "→" to "ArrowRight",
        "F1" to "F1",
        "F2" to "F2",
        "F3" to "F3",
        "F4" to "F4",
        "F5" to "F5",
    )

    private val CODE_DISPLAY_MAP: Map<String, String> = mapOf(
        "Space" to "Space",
        "ShiftLeft" to "Shift",
        "ShiftRight" to "Shift",
        "ControlLeft" to "Ctrl",
        "ControlRight" to "Ctrl",
        "AltLeft" to "Alt",
        "AltRight" to "Alt",
        "MetaLeft" to "Win",
        "MetaRight" to "Win",
        "Escape" to "Esc",
        "Enter" to "Enter",
        "Tab" to "Tab",
        "Delete" to "Del",
        "Backspace" to "⌫",
        "ArrowUp" to "↑",
        "ArrowDown" to "↓",
        "ArrowLeft" to "←",
        "ArrowRight" to "→",
    )

    private val KEY_LETTER_REGEX = Regex("^Key[A-Z]$")
    private val DIGIT_REGEX = Regex("^Digit[0-9]$")

    /** Formats a canonical W3C `KeyboardEvent.code` into a compact button badge label. */
    fun formatKeyCodeLabel(code: String): String {
        val trimmed = code.trim()
        if (trimmed.isEmpty()) return ""
        CODE_DISPLAY_MAP[trimmed]?.let { return it }
        if (KEY_LETTER_REGEX.matches(trimmed)) return trimmed.substring(3)
        if (DIGIT_REGEX.matches(trimmed)) return trimmed.substring(5)
        return trimmed
    }

    /** Returns the 3 landscape-arranged built-in preset profiles matching Telekin Web. */
    fun createDefaultProfiles(): List<KeyMappingProfile> = listOf(
        KeyMappingProfile(
            id = "preset-fps-action",
            name = "动作 / 通用游戏",
            builtin = true,
            opacity = DEFAULT_OPACITY,
            controls = listOf(
                KeyMappingControl.Joystick(
                    id = "fps-joy-wasd",
                    label = "WASD",
                    xFrac = 0.16f,
                    yFrac = 0.70f,
                    sizeDp = 124f,
                    upCode = "KeyW",
                    downCode = "KeyS",
                    leftCode = "KeyA",
                    rightCode = "KeyD",
                    deadzone = DEFAULT_DEADZONE,
                ),
                KeyMappingControl.Button(
                    id = "fps-btn-tab",
                    label = "背包",
                    xFrac = 0.10f,
                    yFrac = 0.20f,
                    sizeDp = 50f,
                    action = KeyMappingButtonAction.Key(code = "Tab", hold = false),
                ),
                KeyMappingControl.Button(
                    id = "fps-btn-esc",
                    label = "菜单",
                    xFrac = 0.20f,
                    yFrac = 0.20f,
                    sizeDp = 50f,
                    action = KeyMappingButtonAction.Key(code = "Escape", hold = false),
                ),
                KeyMappingControl.Button(
                    id = "fps-btn-shift",
                    label = "冲刺",
                    xFrac = 0.12f,
                    yFrac = 0.42f,
                    sizeDp = 56f,
                    action = KeyMappingButtonAction.Key(code = "ShiftLeft", hold = true),
                ),
                KeyMappingControl.Button(
                    id = "fps-btn-e",
                    label = "交互",
                    xFrac = 0.64f,
                    yFrac = 0.56f,
                    sizeDp = 54f,
                    action = KeyMappingButtonAction.Key(code = "KeyE", hold = true),
                ),
                KeyMappingControl.Button(
                    id = "fps-btn-r",
                    label = "换弹",
                    xFrac = 0.68f,
                    yFrac = 0.36f,
                    sizeDp = 52f,
                    action = KeyMappingButtonAction.Key(code = "KeyR", hold = false),
                ),
                KeyMappingControl.Button(
                    id = "fps-btn-space",
                    label = "跳",
                    xFrac = 0.72f,
                    yFrac = 0.82f,
                    sizeDp = 62f,
                    action = KeyMappingButtonAction.Key(code = "Space", hold = true),
                ),
                KeyMappingControl.Wheel(
                    id = "fps-wheel-skills",
                    label = "技能",
                    xFrac = 0.78f,
                    yFrac = 0.62f,
                    sizeDp = 68f,
                    slots = listOf(
                        KeyMappingWheelSlot(id = "slot-1", label = "1", codes = listOf("Digit1")),
                        KeyMappingWheelSlot(id = "slot-2", label = "2", codes = listOf("Digit2")),
                        KeyMappingWheelSlot(id = "slot-3", label = "3", codes = listOf("Digit3")),
                        KeyMappingWheelSlot(id = "slot-4", label = "4", codes = listOf("Digit4")),
                        KeyMappingWheelSlot(id = "slot-q", label = "Q", codes = listOf("KeyQ")),
                        KeyMappingWheelSlot(id = "slot-f", label = "F", codes = listOf("KeyF")),
                    ),
                ),
            ),
        ),
        KeyMappingProfile(
            id = "preset-moba-rpg",
            name = "RPG / 技能轮盘",
            builtin = true,
            opacity = DEFAULT_OPACITY,
            controls = listOf(
                KeyMappingControl.Joystick(
                    id = "moba-joy-wasd",
                    label = "WASD",
                    xFrac = 0.16f,
                    yFrac = 0.70f,
                    sizeDp = 124f,
                    upCode = "KeyW",
                    downCode = "KeyS",
                    leftCode = "KeyA",
                    rightCode = "KeyD",
                    deadzone = DEFAULT_DEADZONE,
                ),
                KeyMappingControl.Button(
                    id = "moba-btn-b",
                    label = "回城",
                    xFrac = 0.14f,
                    yFrac = 0.32f,
                    sizeDp = 52f,
                    action = KeyMappingButtonAction.Key(code = "KeyB", hold = false),
                ),
                KeyMappingControl.Button(
                    id = "moba-btn-f",
                    label = "点燃",
                    xFrac = 0.62f,
                    yFrac = 0.54f,
                    sizeDp = 54f,
                    action = KeyMappingButtonAction.Key(code = "KeyF", hold = false),
                ),
                KeyMappingControl.Button(
                    id = "moba-btn-d",
                    label = "闪现",
                    xFrac = 0.62f,
                    yFrac = 0.76f,
                    sizeDp = 54f,
                    action = KeyMappingButtonAction.Key(code = "KeyD", hold = false),
                ),
                KeyMappingControl.Wheel(
                    id = "moba-wheel-skills",
                    label = "技能",
                    xFrac = 0.78f,
                    yFrac = 0.58f,
                    sizeDp = 72f,
                    slots = listOf(
                        KeyMappingWheelSlot(id = "slot-q", label = "Q", codes = listOf("KeyQ")),
                        KeyMappingWheelSlot(id = "slot-w", label = "W", codes = listOf("KeyW")),
                        KeyMappingWheelSlot(id = "slot-e", label = "E", codes = listOf("KeyE")),
                        KeyMappingWheelSlot(id = "slot-r", label = "R", codes = listOf("KeyR")),
                    ),
                ),
                KeyMappingControl.Button(
                    id = "moba-btn-lmb",
                    label = "左键",
                    xFrac = 0.76f,
                    yFrac = 0.82f,
                    sizeDp = 58f,
                    action = KeyMappingButtonAction.Mouse(button = KeyMappingMouseButton.LEFT, hold = true),
                ),
                KeyMappingControl.Button(
                    id = "moba-btn-rmb",
                    label = "右键",
                    xFrac = 0.84f,
                    yFrac = 0.34f,
                    sizeDp = 56f,
                    action = KeyMappingButtonAction.Mouse(button = KeyMappingMouseButton.RIGHT, hold = true),
                ),
            ),
        ),
        KeyMappingProfile(
            id = "preset-productivity",
            name = "效率 / 剪辑浮层",
            builtin = true,
            opacity = DEFAULT_OPACITY,
            controls = listOf(
                KeyMappingControl.Button(
                    id = "prod-btn-undo",
                    label = "撤销",
                    xFrac = 0.12f,
                    yFrac = 0.44f,
                    sizeDp = 54f,
                    action = KeyMappingButtonAction.Shortcut(codes = listOf("ControlLeft", "KeyZ")),
                ),
                KeyMappingControl.Button(
                    id = "prod-btn-redo",
                    label = "重做",
                    xFrac = 0.22f,
                    yFrac = 0.44f,
                    sizeDp = 54f,
                    action = KeyMappingButtonAction.Shortcut(codes = listOf("ControlLeft", "KeyY")),
                ),
                KeyMappingControl.Button(
                    id = "prod-btn-copy",
                    label = "复制",
                    xFrac = 0.12f,
                    yFrac = 0.64f,
                    sizeDp = 54f,
                    action = KeyMappingButtonAction.Shortcut(codes = listOf("ControlLeft", "KeyC")),
                ),
                KeyMappingControl.Button(
                    id = "prod-btn-paste",
                    label = "粘贴",
                    xFrac = 0.22f,
                    yFrac = 0.64f,
                    sizeDp = 54f,
                    action = KeyMappingButtonAction.Shortcut(codes = listOf("ControlLeft", "KeyV")),
                ),
                KeyMappingControl.Button(
                    id = "prod-btn-save",
                    label = "保存",
                    xFrac = 0.12f,
                    yFrac = 0.82f,
                    sizeDp = 54f,
                    action = KeyMappingButtonAction.Shortcut(codes = listOf("ControlLeft", "KeyS")),
                ),
                KeyMappingControl.Button(
                    id = "prod-btn-play",
                    label = "播放",
                    xFrac = 0.74f,
                    yFrac = 0.82f,
                    sizeDp = 62f,
                    action = KeyMappingButtonAction.Key(code = "Space", hold = false),
                ),
                KeyMappingControl.Wheel(
                    id = "prod-wheel-tools",
                    label = "工具",
                    xFrac = 0.78f,
                    yFrac = 0.56f,
                    sizeDp = 70f,
                    slots = listOf(
                        KeyMappingWheelSlot(id = "slot-esc", label = "Esc", codes = listOf("Escape")),
                        KeyMappingWheelSlot(id = "slot-enter", label = "Enter", codes = listOf("Enter")),
                        KeyMappingWheelSlot(id = "slot-tab", label = "Tab", codes = listOf("Tab")),
                        KeyMappingWheelSlot(id = "slot-del", label = "Del", codes = listOf("Delete")),
                        KeyMappingWheelSlot(id = "slot-wind", label = "Win+D", codes = listOf("MetaLeft", "KeyD")),
                        KeyMappingWheelSlot(id = "slot-alttab", label = "Alt+Tab", codes = listOf("AltLeft", "Tab")),
                    ),
                ),
            ),
        ),
    )

    /**
     * Computes active 8-way joystick key codes in deterministic `up -> down -> left -> right` order.
     *
     * Returns an empty list when the normalized offset `hypot(dx, dy) / max(1, radius)` is inside
     * the clamped deadzone `[0.05, 0.60]`.
     */
    fun computeJoystickActiveKeys(
        dx: Float,
        dy: Float,
        radius: Float,
        deadzone: Float,
        upCode: String,
        downCode: String,
        leftCode: String,
        rightCode: String,
    ): List<String> {
        if (!dx.isFinite() || !dy.isFinite()) return emptyList()
        val safeRadius = if (radius.isFinite()) maxOf(1.0, radius.toDouble()) else 1.0
        val clampedDeadzone = if (deadzone.isFinite()) {
            deadzone.coerceIn(MIN_DEADZONE, MAX_DEADZONE).toDouble()
        } else {
            DEFAULT_DEADZONE.toDouble()
        }
        val dist = hypot(dx.toDouble(), dy.toDouble()) / safeRadius
        if (dist < clampedDeadzone) return emptyList()

        val twoPi = PI * 2.0
        val angleFromTop = (((atan2(dy.toDouble(), dx.toDouble()) + PI / 2.0) % twoPi) + twoPi) % twoPi
        val sector = floor(((angleFromTop + PI / 8.0) % twoPi) / (PI / 4.0)).toInt().coerceIn(0, 7)

        val up = upCode.trim()
        val down = downCode.trim()
        val left = leftCode.trim()
        val right = rightCode.trim()

        val rawKeys = when (sector) {
            0 -> listOf(up)
            1 -> listOf(up, right)
            2 -> listOf(right)
            3 -> listOf(down, right)
            4 -> listOf(down)
            5 -> listOf(down, left)
            6 -> listOf(left)
            7 -> listOf(up, left)
            else -> emptyList()
        }

        val result = ArrayList<String>(rawKeys.size)
        for (code in rawKeys) {
            if (code.isNotEmpty() && code !in result) {
                result.add(code)
            }
        }
        return result
    }

    /**
     * Computes the hit sector index (`0 .. slotCount - 1`) for a radial skill wheel.
     *
     * Slot `0` is centered at the top (`-PI / 2`) with remaining slots arranged clockwise.
     * Returns `-1` when inside [cancelRadiusPx] or when inputs are invalid.
     */
    fun computeWheelSectorIndex(
        dx: Float,
        dy: Float,
        slotCount: Int,
        cancelRadiusPx: Float = DEFAULT_WHEEL_CANCEL_RADIUS_PX,
    ): Int {
        if (!dx.isFinite() || !dy.isFinite() || slotCount <= 0) return -1
        val cancelRadius = if (cancelRadiusPx.isFinite()) {
            maxOf(0.0, cancelRadiusPx.toDouble())
        } else {
            DEFAULT_WHEEL_CANCEL_RADIUS_PX.toDouble()
        }
        if (hypot(dx.toDouble(), dy.toDouble()) < cancelRadius) return -1

        val twoPi = PI * 2.0
        val sectorSpan = twoPi / slotCount.toDouble()
        val angleFromTop = (((atan2(dy.toDouble(), dx.toDouble()) + PI / 2.0) % twoPi) + twoPi) % twoPi
        val shifted = (angleFromTop + sectorSpan / 2.0) % twoPi
        return floor(shifted / sectorSpan).toInt().coerceIn(0, slotCount - 1)
    }

    /**
     * Strictly validates and clamps a [KeyMappingProfile]:
     * - coordinates clamped to `0.05..0.95`;
     * - sizes rounded and clamped to `38..180`;
     * - opacity clamped to `0.25..0.95`;
     * - wheel slots bounded to `2..8` and controls capped at `32`.
     */
    fun sanitizeProfile(profile: KeyMappingProfile): KeyMappingProfile? {
        val id = sanitizeNonEmptyString(profile.id, MAX_PROFILE_ID_LENGTH) ?: return null
        val name = sanitizeNonEmptyString(profile.name, MAX_PROFILE_NAME_LENGTH) ?: return null
        if (!profile.opacity.isFinite()) return null
        val opacity = profile.opacity.coerceIn(MIN_OPACITY, MAX_OPACITY)

        val controls = ArrayList<KeyMappingControl>(minOf(profile.controls.size, MAX_CONTROLS_PER_PROFILE))
        val seenIds = HashSet<String>()
        for (rawControl in profile.controls.take(MAX_CONTROLS_PER_PROFILE)) {
            val sanitized = sanitizeControl(rawControl) ?: return null
            val uniqueId = if (seenIds.contains(sanitized.id)) {
                "${sanitized.id}-${controls.size + 1}"
            } else {
                sanitized.id
            }
            seenIds.add(uniqueId)
            controls.add(
                if (uniqueId == sanitized.id) {
                    sanitized
                } else {
                    withControlId(sanitized, uniqueId)
                },
            )
        }

        return KeyMappingProfile(
            id = id,
            name = name,
            builtin = profile.builtin,
            opacity = opacity,
            controls = controls,
        )
    }

    /** Encodes a list of profiles as a compact JSON array string (wire-compatible with Telekin Web). */
    fun encodeProfilesJson(profiles: List<KeyMappingProfile>): String {
        val sanitizedList = ArrayList<KeyMappingProfile>()
        val seenIds = HashSet<String>()
        for (item in profiles) {
            val sanitized = sanitizeProfile(item) ?: continue
            if (seenIds.add(sanitized.id)) {
                sanitizedList.add(sanitized)
            }
        }
        val payload = if (sanitizedList.isNotEmpty()) sanitizedList else createDefaultProfiles()
        return PureJson.stringify(payload.map { profileToMap(it) }, prettyIndent = 0)
    }

    /** Decodes a persisted JSON array of key-mapping profiles; returns `null` when absent or corrupt. */
    fun decodeProfilesJson(raw: String?): List<KeyMappingProfile>? {
        if (raw.isNullOrBlank()) return null
        val parsed = try {
            PureJson.parse(raw)
        } catch (_: Exception) {
            return null
        }
        val array = parsed as? List<*> ?: return null
        val profiles = ArrayList<KeyMappingProfile>()
        val seenIds = HashSet<String>()
        for (entry in array) {
            val sanitized = parseProfileFromAny(entry) ?: continue
            if (seenIds.add(sanitized.id)) {
                profiles.add(sanitized)
            }
        }
        return profiles.takeIf { it.isNotEmpty() }
    }

    /** Exports a single profile inside the versioned `{ schemaVersion: 1, profile }` JSON envelope. */
    fun exportProfileJson(profile: KeyMappingProfile): String {
        val normalized = sanitizeProfile(profile) ?: profile
        val envelope = linkedMapOf<String, Any?>(
            "schemaVersion" to KEY_MAPPING_SCHEMA_VERSION,
            "profile" to profileToMap(normalized),
        )
        return PureJson.stringify(envelope, prettyIndent = 2)
    }

    /**
     * Parses and validates an imported profile JSON string, accepting both the versioned
     * `{ schemaVersion: 1, profile }` envelope and a bare `KeyMappingProfile` object.
     */
    fun importProfileJson(raw: String): Result<KeyMappingProfile> {
        if (raw.isBlank()) {
            return Result.failure(IllegalArgumentException("请先粘贴要导入的键位配置 JSON 内容"))
        }

        val parsed = try {
            PureJson.parse(raw)
        } catch (_: Exception) {
            return Result.failure(IllegalArgumentException("JSON 语法格式有误，请检查括号、引号和逗号是否完整"))
        }

        @Suppress("UNCHECKED_CAST")
        val root = parsed as? Map<String, Any?>
            ?: return Result.failure(IllegalArgumentException("JSON 根节点必须是键位方案对象"))

        val candidate: Any? = if (root.containsKey("profile") || root.containsKey("schemaVersion")) {
            if (root.containsKey("schemaVersion")) {
                val versionVal = root["schemaVersion"]
                val versionMatches = versionVal is Number &&
                    versionVal.toDouble() == KEY_MAPPING_SCHEMA_VERSION.toDouble()
                if (!versionMatches) {
                    return Result.failure(
                        IllegalArgumentException(
                            "不支持的配置版本（schemaVersion=$versionVal），当前仅支持版本 $KEY_MAPPING_SCHEMA_VERSION",
                        ),
                    )
                }
            }
            if (!root.containsKey("profile")) {
                return Result.failure(IllegalArgumentException("缺少 profile 字段，请确认导出 JSON 结构完整"))
            }
            root["profile"]
        } else {
            root
        }

        val sanitized = parseProfileFromAny(candidate)
            ?: return Result.failure(
                IllegalArgumentException(
                    "键位方案结构校验失败：请检查方案 ID、名称、控件坐标/动作绑定及轮盘槽位（需 2~8 项）",
                ),
            )

        if (sanitized.controls.isEmpty()) {
            return Result.failure(
                IllegalArgumentException("键位方案至少需要包含 1 个有效控件，无法导入空方案"),
            )
        }

        return Result.success(sanitized)
    }

    /**
     * Converts legacy flat [KeymapItem] entries into a custom [KeyMappingProfile] so existing
     * customized Android overlays migrate cleanly without losing user bindings.
     */
    fun migrateLegacyKeymapItems(items: List<KeymapItem>): KeyMappingProfile {
        val controls = ArrayList<KeyMappingControl>()
        val seenIds = HashSet<String>()
        for (item in items) {
            if (controls.size >= MAX_CONTROLS_PER_PROFILE) break
            val baseId = sanitizeNonEmptyString(item.id, MAX_CONTROL_ID_LENGTH) ?: continue
            val code = sanitizeNonEmptyString(item.keyCode, MAX_CODE_LENGTH) ?: continue
            val label = sanitizeNonEmptyString(item.label, MAX_CONTROL_LABEL_LENGTH)
                ?: formatKeyCodeLabel(code).take(MAX_CONTROL_LABEL_LENGTH).ifEmpty { "键" }
            val uniqueId = if (seenIds.contains(baseId)) "$baseId-${controls.size + 1}" else baseId
            seenIds.add(uniqueId)
            val safeX = (if (item.xFrac.isFinite()) item.xFrac else 0.5f).coerceIn(MIN_COORD, MAX_COORD)
            val safeY = (if (item.yFrac.isFinite()) item.yFrac else 0.5f).coerceIn(MIN_COORD, MAX_COORD)
            val safeSize = (if (item.sizeDp.isFinite()) item.sizeDp else 52f)
                .coerceIn(MIN_SIZE_DP, MAX_SIZE_DP)
                .roundToInt()
                .toFloat()

            controls.add(
                KeyMappingControl.Button(
                    id = uniqueId,
                    label = label,
                    xFrac = safeX,
                    yFrac = safeY,
                    sizeDp = safeSize,
                    action = KeyMappingButtonAction.Key(code = code, hold = true),
                ),
            )
        }

        return KeyMappingProfile(
            id = "migrated-legacy-keymap",
            name = "自定义键位（已迁移）",
            builtin = false,
            opacity = DEFAULT_OPACITY,
            controls = controls,
        )
    }

    private fun sanitizeNonEmptyString(raw: String?, maxLen: Int): String? {
        val trimmed = raw?.trim() ?: return null
        if (trimmed.isEmpty()) return null
        return trimmed.take(maxLen)
    }

    private fun sanitizeCodeList(raw: List<String>): List<String>? {
        val codes = ArrayList<String>()
        for (entry in raw) {
            val code = sanitizeNonEmptyString(entry, MAX_CODE_LENGTH) ?: return null
            if (code !in codes) {
                codes.add(code)
            }
            if (codes.size >= MAX_CODES_PER_ACTION) break
        }
        return codes.takeIf { it.isNotEmpty() }
    }

    private fun sanitizeButtonAction(action: KeyMappingButtonAction): KeyMappingButtonAction? {
        return when (action) {
            is KeyMappingButtonAction.Key -> {
                val code = sanitizeNonEmptyString(action.code, MAX_CODE_LENGTH) ?: return null
                KeyMappingButtonAction.Key(code = code, hold = action.hold)
            }

            is KeyMappingButtonAction.Shortcut -> {
                val codes = sanitizeCodeList(action.codes) ?: return null
                KeyMappingButtonAction.Shortcut(codes = codes)
            }

            is KeyMappingButtonAction.Mouse -> {
                KeyMappingButtonAction.Mouse(button = action.button, hold = action.hold)
            }

            is KeyMappingButtonAction.Macro -> {
                val macroId = sanitizeNonEmptyString(action.macroId, MAX_CONTROL_ID_LENGTH) ?: return null
                KeyMappingButtonAction.Macro(macroId = macroId)
            }
        }
    }

    private fun sanitizeControl(control: KeyMappingControl): KeyMappingControl? {
        val id = sanitizeNonEmptyString(control.id, MAX_CONTROL_ID_LENGTH) ?: return null
        val label = sanitizeNonEmptyString(control.label, MAX_CONTROL_LABEL_LENGTH) ?: return null
        if (!control.xFrac.isFinite() || !control.yFrac.isFinite() || !control.sizeDp.isFinite()) {
            return null
        }
        val x = control.xFrac.coerceIn(0f, 1f).coerceIn(MIN_COORD, MAX_COORD)
        val y = control.yFrac.coerceIn(0f, 1f).coerceIn(MIN_COORD, MAX_COORD)
        val size = control.sizeDp.coerceIn(MIN_SIZE_DP, MAX_SIZE_DP).roundToInt().toFloat()

        return when (control) {
            is KeyMappingControl.Button -> {
                val action = sanitizeButtonAction(control.action) ?: return null
                KeyMappingControl.Button(
                    id = id,
                    label = label,
                    xFrac = x,
                    yFrac = y,
                    sizeDp = size,
                    action = action,
                )
            }

            is KeyMappingControl.Joystick -> {
                val up = sanitizeNonEmptyString(control.upCode, MAX_CODE_LENGTH) ?: return null
                val down = sanitizeNonEmptyString(control.downCode, MAX_CODE_LENGTH) ?: return null
                val left = sanitizeNonEmptyString(control.leftCode, MAX_CODE_LENGTH) ?: return null
                val right = sanitizeNonEmptyString(control.rightCode, MAX_CODE_LENGTH) ?: return null
                if (!control.deadzone.isFinite()) return null
                val dz = control.deadzone.coerceIn(MIN_DEADZONE, MAX_DEADZONE)
                KeyMappingControl.Joystick(
                    id = id,
                    label = label,
                    xFrac = x,
                    yFrac = y,
                    sizeDp = size,
                    upCode = up,
                    downCode = down,
                    leftCode = left,
                    rightCode = right,
                    deadzone = dz,
                )
            }

            is KeyMappingControl.Wheel -> {
                val slots = ArrayList<KeyMappingWheelSlot>()
                val seenSlotIds = HashSet<String>()
                for (rawSlot in control.slots.take(MAX_WHEEL_SLOTS)) {
                    val slotId = sanitizeNonEmptyString(rawSlot.id, MAX_SLOT_ID_LENGTH) ?: return null
                    val slotLabel = sanitizeNonEmptyString(rawSlot.label, MAX_SLOT_LABEL_LENGTH) ?: return null
                    val codes = sanitizeCodeList(rawSlot.codes) ?: return null
                    val uniqueSlotId = if (seenSlotIds.contains(slotId)) {
                        "$slotId-${slots.size + 1}"
                    } else {
                        slotId
                    }
                    seenSlotIds.add(uniqueSlotId)
                    slots.add(KeyMappingWheelSlot(id = uniqueSlotId, label = slotLabel, codes = codes))
                }
                if (slots.size < MIN_WHEEL_SLOTS) return null
                KeyMappingControl.Wheel(
                    id = id,
                    label = label,
                    xFrac = x,
                    yFrac = y,
                    sizeDp = size,
                    slots = slots,
                )
            }
        }
    }

    private fun withControlId(control: KeyMappingControl, newId: String): KeyMappingControl = when (control) {
        is KeyMappingControl.Button -> control.copy(id = newId)
        is KeyMappingControl.Joystick -> control.copy(id = newId)
        is KeyMappingControl.Wheel -> control.copy(id = newId)
    }

    private fun profileToMap(profile: KeyMappingProfile): Map<String, Any?> {
        val map = linkedMapOf<String, Any?>(
            "id" to profile.id,
            "name" to profile.name,
            "opacity" to profile.opacity,
            "controls" to profile.controls.map { controlToMap(it) },
        )
        if (profile.builtin) {
            map["builtin"] = true
        }
        return map
    }

    private fun controlToMap(control: KeyMappingControl): Map<String, Any?> = when (control) {
        is KeyMappingControl.Button -> linkedMapOf(
            "kind" to "button",
            "id" to control.id,
            "label" to control.label,
            "x" to control.xFrac,
            "y" to control.yFrac,
            "size" to control.sizeDp,
            "action" to actionToMap(control.action),
        )

        is KeyMappingControl.Joystick -> linkedMapOf(
            "kind" to "joystick",
            "id" to control.id,
            "label" to control.label,
            "x" to control.xFrac,
            "y" to control.yFrac,
            "size" to control.sizeDp,
            "upCode" to control.upCode,
            "downCode" to control.downCode,
            "leftCode" to control.leftCode,
            "rightCode" to control.rightCode,
            "deadzone" to control.deadzone,
        )

        is KeyMappingControl.Wheel -> linkedMapOf(
            "kind" to "wheel",
            "id" to control.id,
            "label" to control.label,
            "x" to control.xFrac,
            "y" to control.yFrac,
            "size" to control.sizeDp,
            "slots" to control.slots.map { slot ->
                linkedMapOf(
                    "id" to slot.id,
                    "label" to slot.label,
                    "codes" to slot.codes,
                )
            },
        )
    }

    private fun actionToMap(action: KeyMappingButtonAction): Map<String, Any?> = when (action) {
        is KeyMappingButtonAction.Key -> linkedMapOf(
            "type" to "key",
            "code" to action.code,
            "hold" to action.hold,
        )

        is KeyMappingButtonAction.Shortcut -> linkedMapOf(
            "type" to "shortcut",
            "codes" to action.codes,
        )

        is KeyMappingButtonAction.Mouse -> linkedMapOf(
            "type" to "mouse",
            "button" to action.button.wireValue,
            "hold" to action.hold,
        )

        is KeyMappingButtonAction.Macro -> linkedMapOf(
            "type" to "macro",
            "macroId" to action.macroId,
        )
    }

    private fun parseProfileFromAny(raw: Any?): KeyMappingProfile? {
        @Suppress("UNCHECKED_CAST")
        val map = raw as? Map<String, Any?> ?: return null
        val id = map["id"] as? String ?: return null
        val name = map["name"] as? String ?: return null

        val builtinVal = map["builtin"]
        val builtin = when (builtinVal) {
            null -> false
            is Boolean -> builtinVal
            else -> return null
        }

        val opacityVal = map["opacity"]
        val opacity = when {
            opacityVal == null -> DEFAULT_OPACITY
            opacityVal is Number -> opacityVal.toFloat()
            else -> return null
        }

        val rawControls = map["controls"] as? List<*> ?: return null
        val controls = ArrayList<KeyMappingControl>(minOf(rawControls.size, MAX_CONTROLS_PER_PROFILE))
        for (rawControl in rawControls.take(MAX_CONTROLS_PER_PROFILE)) {
            val control = parseControlFromAny(rawControl) ?: return null
            controls.add(control)
        }

        return sanitizeProfile(
            KeyMappingProfile(
                id = id,
                name = name,
                builtin = builtin,
                opacity = opacity,
                controls = controls,
            ),
        )
    }

    private fun parseControlFromAny(raw: Any?): KeyMappingControl? {
        @Suppress("UNCHECKED_CAST")
        val map = raw as? Map<String, Any?> ?: return null
        val kind = map["kind"] as? String ?: return null
        val id = map["id"] as? String ?: return null
        val label = map["label"] as? String ?: return null
        val xNum = (map["x"] ?: map["xFrac"]) as? Number ?: return null
        val yNum = (map["y"] ?: map["yFrac"]) as? Number ?: return null
        val sizeNum = (map["size"] ?: map["sizeDp"]) as? Number ?: return null
        val x = xNum.toFloat()
        val y = yNum.toFloat()
        val size = sizeNum.toFloat()

        return when (kind) {
            "button" -> {
                val action = parseActionFromAny(map["action"]) ?: return null
                KeyMappingControl.Button(
                    id = id,
                    label = label,
                    xFrac = x,
                    yFrac = y,
                    sizeDp = size,
                    action = action,
                )
            }

            "joystick" -> {
                val up = map["upCode"] as? String ?: return null
                val down = map["downCode"] as? String ?: return null
                val left = map["leftCode"] as? String ?: return null
                val right = map["rightCode"] as? String ?: return null
                val dzVal = map["deadzone"]
                val dz = when {
                    dzVal == null -> DEFAULT_DEADZONE
                    dzVal is Number -> dzVal.toFloat()
                    else -> return null
                }
                KeyMappingControl.Joystick(
                    id = id,
                    label = label,
                    xFrac = x,
                    yFrac = y,
                    sizeDp = size,
                    upCode = up,
                    downCode = down,
                    leftCode = left,
                    rightCode = right,
                    deadzone = dz,
                )
            }

            "wheel" -> {
                val rawSlots = map["slots"] as? List<*> ?: return null
                val slots = ArrayList<KeyMappingWheelSlot>()
                for (rawSlot in rawSlots.take(MAX_WHEEL_SLOTS)) {
                    @Suppress("UNCHECKED_CAST")
                    val slotMap = rawSlot as? Map<String, Any?> ?: return null
                    val slotId = slotMap["id"] as? String ?: return null
                    val slotLabel = slotMap["label"] as? String ?: return null
                    val codes = parseStringListStrict(slotMap["codes"]) ?: return null
                    slots.add(KeyMappingWheelSlot(id = slotId, label = slotLabel, codes = codes))
                }
                KeyMappingControl.Wheel(
                    id = id,
                    label = label,
                    xFrac = x,
                    yFrac = y,
                    sizeDp = size,
                    slots = slots,
                )
            }

            else -> null
        }
    }

    private fun parseActionFromAny(raw: Any?): KeyMappingButtonAction? {
        @Suppress("UNCHECKED_CAST")
        val map = raw as? Map<String, Any?> ?: return null
        val type = map["type"] as? String ?: return null
        return when (type) {
            "key" -> {
                val code = map["code"] as? String ?: return null
                val holdVal = map["hold"]
                val hold = when (holdVal) {
                    null -> false
                    is Boolean -> holdVal
                    else -> return null
                }
                KeyMappingButtonAction.Key(code = code, hold = hold)
            }

            "shortcut" -> {
                val codes = parseStringListStrict(map["codes"]) ?: return null
                KeyMappingButtonAction.Shortcut(codes = codes)
            }

            "mouse" -> {
                val buttonStr = map["button"] as? String ?: return null
                val button = KeyMappingMouseButton.fromWire(buttonStr) ?: return null
                val holdVal = map["hold"]
                val hold = when (holdVal) {
                    null -> false
                    is Boolean -> holdVal
                    else -> return null
                }
                KeyMappingButtonAction.Mouse(button = button, hold = hold)
            }

            "macro" -> {
                val macroId = map["macroId"] as? String ?: return null
                KeyMappingButtonAction.Macro(macroId = macroId)
            }

            else -> null
        }
    }

    private fun parseStringListStrict(raw: Any?): List<String>? {
        val list = raw as? List<*> ?: return null
        val result = ArrayList<String>(list.size)
        for (entry in list) {
            val s = entry as? String ?: return null
            result.add(s)
        }
        return result
    }
}

/**
 * Self-contained pure-Kotlin RFC-8259 JSON parser and serializer shared across `input` models.
 *
 * Avoids Android `org.json` stubbing issues under JVM unit tests (`isReturnDefaultValues = true`)
 * while producing standard JSON wire-compatible with Telekin Web.
 */
internal object PureJson {

    private const val MAX_DEPTH = 64

    fun parse(text: String): Any? {
        val parser = Parser(text)
        val value = parser.parseValue(depth = 0)
        parser.skipWhitespace()
        if (!parser.isAtEnd()) {
            throw IllegalArgumentException("Unexpected trailing JSON content at index ${parser.pos}")
        }
        return value
    }

    fun stringify(value: Any?, prettyIndent: Int = 0): String {
        val sb = StringBuilder()
        writeValue(sb, value, prettyIndent, currentIndent = 0)
        return sb.toString()
    }

    private fun writeValue(sb: StringBuilder, value: Any?, prettyIndent: Int, currentIndent: Int) {
        when (value) {
            null -> sb.append("null")
            is Boolean -> sb.append(if (value) "true" else "false")
            is Int, is Long, is Short, is Byte -> sb.append(value.toString())
            is Float -> {
                if (!value.isFinite()) {
                    sb.append("null")
                } else if (value % 1f == 0f && value >= -16_777_216f && value <= 16_777_216f) {
                    sb.append(value.toLong())
                } else {
                    sb.append(value.toString())
                }
            }

            is Double -> {
                if (!value.isFinite()) {
                    sb.append("null")
                } else if (value % 1.0 == 0.0 && value >= -9_007_199_254_740_992.0 && value <= 9_007_199_254_740_992.0) {
                    sb.append(value.toLong())
                } else {
                    sb.append(value.toString())
                }
            }

            is String -> writeEscapedString(sb, value)
            is List<*> -> writeArray(sb, value, prettyIndent, currentIndent)
            is Map<*, *> -> writeObject(sb, value, prettyIndent, currentIndent)
            else -> writeEscapedString(sb, value.toString())
        }
    }

    private fun writeArray(sb: StringBuilder, list: List<*>, prettyIndent: Int, currentIndent: Int) {
        if (list.isEmpty()) {
            sb.append("[]")
            return
        }
        sb.append('[')
        val nextIndent = currentIndent + prettyIndent
        for (i in list.indices) {
            if (i > 0) sb.append(',')
            if (prettyIndent > 0) {
                sb.append('\n')
                appendSpaces(sb, nextIndent)
            }
            writeValue(sb, list[i], prettyIndent, nextIndent)
        }
        if (prettyIndent > 0) {
            sb.append('\n')
            appendSpaces(sb, currentIndent)
        }
        sb.append(']')
    }

    private fun writeObject(sb: StringBuilder, map: Map<*, *>, prettyIndent: Int, currentIndent: Int) {
        if (map.isEmpty()) {
            sb.append("{}")
            return
        }
        sb.append('{')
        val nextIndent = currentIndent + prettyIndent
        var first = true
        for ((k, v) in map) {
            if (!first) sb.append(',')
            first = false
            if (prettyIndent > 0) {
                sb.append('\n')
                appendSpaces(sb, nextIndent)
            }
            writeEscapedString(sb, k.toString())
            sb.append(if (prettyIndent > 0) ": " else ":")
            writeValue(sb, v, prettyIndent, nextIndent)
        }
        if (prettyIndent > 0) {
            sb.append('\n')
            appendSpaces(sb, currentIndent)
        }
        sb.append('}')
    }

    private fun appendSpaces(sb: StringBuilder, count: Int) {
        repeat(count) { sb.append(' ') }
    }

    private fun writeEscapedString(sb: StringBuilder, str: String) {
        sb.append('"')
        for (c in str) {
            when (c) {
                '"' -> sb.append("\\\"")
                '\\' -> sb.append("\\\\")
                '\b' -> sb.append("\\b")
                '\u000C' -> sb.append("\\f")
                '\n' -> sb.append("\\n")
                '\r' -> sb.append("\\r")
                '\t' -> sb.append("\\t")
                else -> {
                    if (c.code < 0x20) {
                        sb.append("\\u")
                        sb.append(c.code.toString(16).padStart(4, '0'))
                    } else {
                        sb.append(c)
                    }
                }
            }
        }
        sb.append('"')
    }

    private class Parser(private val src: String) {
        var pos: Int = 0
            private set

        fun isAtEnd(): Boolean = pos >= src.length

        fun skipWhitespace() {
            while (pos < src.length) {
                when (src[pos]) {
                    ' ', '\t', '\n', '\r' -> pos++
                    else -> return
                }
            }
        }

        fun parseValue(depth: Int): Any? {
            if (depth > MAX_DEPTH) {
                throw IllegalArgumentException("JSON nesting exceeds maximum depth ($MAX_DEPTH)")
            }
            skipWhitespace()
            if (isAtEnd()) throw IllegalArgumentException("Unexpected end of JSON input")
            return when (src[pos]) {
                '{' -> parseObject(depth + 1)
                '[' -> parseArray(depth + 1)
                '"' -> parseString()
                't' -> parseLiteral("true", true)
                'f' -> parseLiteral("false", false)
                'n' -> parseLiteral("null", null)
                '-', in '0'..'9' -> parseNumber()
                else -> throw IllegalArgumentException("Unexpected character '${src[pos]}' at index $pos")
            }
        }

        private fun parseObject(depth: Int): Map<String, Any?> {
            expect('{')
            skipWhitespace()
            val map = LinkedHashMap<String, Any?>()
            if (!isAtEnd() && src[pos] == '}') {
                pos++
                return map
            }
            while (true) {
                skipWhitespace()
                if (isAtEnd() || src[pos] != '"') {
                    throw IllegalArgumentException("Expected string key at index $pos")
                }
                val key = parseString()
                skipWhitespace()
                expect(':')
                val value = parseValue(depth)
                map[key] = value
                skipWhitespace()
                if (isAtEnd()) throw IllegalArgumentException("Unterminated JSON object")
                when (src[pos]) {
                    ',' -> pos++
                    '}' -> {
                        pos++
                        return map
                    }

                    else -> throw IllegalArgumentException("Expected ',' or '}' at index $pos")
                }
            }
        }

        private fun parseArray(depth: Int): List<Any?> {
            expect('[')
            skipWhitespace()
            val list = ArrayList<Any?>()
            if (!isAtEnd() && src[pos] == ']') {
                pos++
                return list
            }
            while (true) {
                list.add(parseValue(depth))
                skipWhitespace()
                if (isAtEnd()) throw IllegalArgumentException("Unterminated JSON array")
                when (src[pos]) {
                    ',' -> pos++
                    ']' -> {
                        pos++
                        return list
                    }

                    else -> throw IllegalArgumentException("Expected ',' or ']' at index $pos")
                }
            }
        }

        private fun parseString(): String {
            expect('"')
            val sb = StringBuilder()
            while (pos < src.length) {
                val c = src[pos++]
                when {
                    c == '"' -> return sb.toString()
                    c == '\\' -> {
                        if (pos >= src.length) {
                            throw IllegalArgumentException("Unterminated escape sequence")
                        }
                        when (val esc = src[pos++]) {
                            '"' -> sb.append('"')
                            '\\' -> sb.append('\\')
                            '/' -> sb.append('/')
                            'b' -> sb.append('\b')
                            'f' -> sb.append('\u000C')
                            'n' -> sb.append('\n')
                            'r' -> sb.append('\r')
                            't' -> sb.append('\t')
                            'u' -> {
                                if (pos + 4 > src.length) {
                                    throw IllegalArgumentException("Incomplete unicode escape")
                                }
                                val hex = src.substring(pos, pos + 4)
                                val code = hex.toIntOrNull(16)
                                    ?: throw IllegalArgumentException("Invalid unicode escape \\u$hex")
                                sb.append(code.toChar())
                                pos += 4
                            }

                            else -> throw IllegalArgumentException("Invalid escape character '\\$esc'")
                        }
                    }

                    c.code < 0x20 -> throw IllegalArgumentException("Unescaped control character in string")
                    else -> sb.append(c)
                }
            }
            throw IllegalArgumentException("Unterminated JSON string")
        }

        private fun parseNumber(): Number {
            val start = pos
            var isFloating = false
            if (!isAtEnd() && src[pos] == '-') pos++
            if (isAtEnd()) throw IllegalArgumentException("Invalid JSON number at index $start")
            if (src[pos] == '0') {
                pos++
            } else if (src[pos] in '1'..'9') {
                while (pos < src.length && src[pos] in '0'..'9') pos++
            } else {
                throw IllegalArgumentException("Invalid JSON number at index $start")
            }

            if (pos < src.length && src[pos] == '.') {
                isFloating = true
                pos++
                val fracStart = pos
                while (pos < src.length && src[pos] in '0'..'9') pos++
                if (pos == fracStart) {
                    throw IllegalArgumentException("Expected fractional digits at index $pos")
                }
            }

            if (pos < src.length && (src[pos] == 'e' || src[pos] == 'E')) {
                isFloating = true
                pos++
                if (pos < src.length && (src[pos] == '+' || src[pos] == '-')) pos++
                val expStart = pos
                while (pos < src.length && src[pos] in '0'..'9') pos++
                if (pos == expStart) {
                    throw IllegalArgumentException("Expected exponent digits at index $pos")
                }
            }

            val token = src.substring(start, pos)
            if (!isFloating) {
                token.toLongOrNull()?.let { return it }
            }
            val d = token.toDoubleOrNull()
                ?: throw IllegalArgumentException("Invalid JSON number '$token'")
            if (!d.isFinite()) {
                throw IllegalArgumentException("Non-finite JSON number '$token'")
            }
            return d
        }

        private fun <T> parseLiteral(expected: String, value: T): T {
            if (!src.startsWith(expected, pos)) {
                throw IllegalArgumentException("Expected '$expected' at index $pos")
            }
            pos += expected.length
            return value
        }

        private fun expect(ch: Char) {
            if (isAtEnd() || src[pos] != ch) {
                throw IllegalArgumentException("Expected '$ch' at index $pos")
            }
            pos++
        }
    }
}
