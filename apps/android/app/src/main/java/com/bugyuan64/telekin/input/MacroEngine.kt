package com.bugyuan64.telekin.input

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import kotlin.math.roundToInt

/**
 * Single sequential step inside a multi-step remote macro.
 */
sealed class MacroStep {
    abstract val delayMs: Int

    data class Shortcut(
        val codes: List<String>,
        override val delayMs: Int = 80,
    ) : MacroStep()

    data class Key(
        val code: String,
        override val delayMs: Int = 80,
    ) : MacroStep()

    data class Text(
        val text: String,
        override val delayMs: Int = 80,
    ) : MacroStep()
}

/**
 * Discriminator for a [NamedRemoteShortcut].
 */
enum class NamedShortcutKind(val wireValue: String) {
    SHORTCUT("shortcut"),
    MACRO("macro");

    companion object {
        fun fromWire(raw: String?): NamedShortcutKind? = when (raw?.trim()?.lowercase(Locale.ROOT)) {
            "shortcut" -> SHORTCUT
            "macro" -> MACRO
            else -> null
        }
    }
}

/**
 * User-editable named remote shortcut or multi-step macro (wire-compatible with Telekin Web).
 */
data class NamedRemoteShortcut(
    val id: String,
    val name: String,
    val kind: NamedShortcutKind,
    val codes: List<String> = emptyList(),
    val steps: List<MacroStep> = emptyList(),
    val builtin: Boolean = false,
) {
    /**
     * Serializes this item to an Android `org.json.JSONObject`.
     * For JVM-safe pure-Kotlin string persistence, prefer [MacroEngine.encodeNamedShortcutsJson].
     */
    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("name", name)
        put("kind", kind.wireValue)
        if (builtin) {
            put("builtin", true)
        }
        when (kind) {
            NamedShortcutKind.SHORTCUT -> {
                val arr = JSONArray()
                for (code in codes) arr.put(code)
                put("codes", arr)
            }

            NamedShortcutKind.MACRO -> {
                val arr = JSONArray()
                for (step in steps) {
                    val stepObj = JSONObject()
                    stepObj.put("delayMs", step.delayMs)
                    when (step) {
                        is MacroStep.Shortcut -> {
                            stepObj.put("kind", "shortcut")
                            val codeArr = JSONArray()
                            for (code in step.codes) codeArr.put(code)
                            stepObj.put("codes", codeArr)
                        }

                        is MacroStep.Key -> {
                            stepObj.put("kind", "key")
                            stepObj.put("code", step.code)
                        }

                        is MacroStep.Text -> {
                            stepObj.put("kind", "text")
                            stepObj.put("text", step.text)
                        }
                    }
                    arr.put(stepObj)
                }
                put("steps", arr)
            }
        }
    }

    companion object {
        /**
         * Parses a [NamedRemoteShortcut] from an Android `org.json.JSONObject`, returning `null`
         * if required fields are missing or invalid.
         */
        fun fromJson(obj: JSONObject): NamedRemoteShortcut? {
            val id = obj.optString("id", "").trim()
            val name = obj.optString("name", "").trim()
            val kind = NamedShortcutKind.fromWire(obj.optString("kind", "")) ?: return null
            if (id.isEmpty() || name.isEmpty()) return null
            val builtin = obj.optBoolean("builtin", false)

            return when (kind) {
                NamedShortcutKind.SHORTCUT -> {
                    val rawCodes = obj.optJSONArray("codes") ?: return null
                    val codes = ArrayList<String>(rawCodes.length())
                    for (i in 0 until rawCodes.length()) {
                        val code = rawCodes.optString(i, "").trim()
                        if (code.isNotEmpty()) codes.add(code)
                    }
                    MacroEngine.sanitizeNamedShortcut(
                        NamedRemoteShortcut(
                            id = id,
                            name = name,
                            kind = NamedShortcutKind.SHORTCUT,
                            codes = codes,
                            builtin = builtin,
                        ),
                    )
                }

                NamedShortcutKind.MACRO -> {
                    val rawSteps = obj.optJSONArray("steps") ?: return null
                    val steps = ArrayList<MacroStep>(rawSteps.length())
                    for (i in 0 until rawSteps.length()) {
                        val stepObj = rawSteps.optJSONObject(i) ?: continue
                        val delayMs = stepObj.optInt("delayMs", 0)
                        val step = when (stepObj.optString("kind", "").trim().lowercase(Locale.ROOT)) {
                            "shortcut" -> {
                                val arr = stepObj.optJSONArray("codes") ?: continue
                                val stepCodes = ArrayList<String>(arr.length())
                                for (j in 0 until arr.length()) {
                                    val c = arr.optString(j, "").trim()
                                    if (c.isNotEmpty()) stepCodes.add(c)
                                }
                                MacroStep.Shortcut(codes = stepCodes, delayMs = delayMs)
                            }

                            "key" -> MacroStep.Key(
                                code = stepObj.optString("code", ""),
                                delayMs = delayMs,
                            )

                            "text" -> MacroStep.Text(
                                text = stepObj.optString("text", ""),
                                delayMs = delayMs,
                            )

                            else -> continue
                        }
                        steps.add(step)
                    }
                    MacroEngine.sanitizeNamedShortcut(
                        NamedRemoteShortcut(
                            id = id,
                            name = name,
                            kind = NamedShortcutKind.MACRO,
                            steps = steps,
                            builtin = builtin,
                        ),
                    )
                }
            }
        }
    }
}

/**
 * Host input callbacks consumed by [MacroEngine.executeNamedShortcut].
 */
interface MacroCallbacks {
    fun sendKey(code: String, pressed: Boolean)
    fun sendShortcut(codes: List<String>)
    fun sendText(text: String)
    fun releaseAllKeys()
}

/**
 * Completion summary returned by [MacroEngine.executeNamedShortcut].
 */
data class MacroExecutionResult(
    val completed: Boolean,
    val stepsExecuted: Int,
)

/**
 * Pure-Kotlin editable named shortcuts and cancellable multi-step macro engine.
 *
 * Parity port of `apps/web/src/components/remote/MobileMacros.ts` and the macro line
 * serializer/parser from `NamedShortcutsSection.tsx`.
 */
object MacroEngine {

    const val MAX_NAMED_SHORTCUTS = 40
    const val MAX_MACRO_STEPS = 20
    const val MAX_MACRO_STEP_DELAY_MS = 2000
    const val MAX_SHORTCUT_NAME_LENGTH = 32
    const val MAX_SHORTCUT_CODES = 6

    private const val DEFAULT_MACRO_STEP_DELAY_MS = 80

    private val NUMPAD_PLUS_REGEX = Regex("(?:numpad|num)\\s*\\+", RegexOption.IGNORE_CASE)
    private val STANDALONE_PLUS_REGEX = Regex("(^|\\+)\\s*\\+(?=\\s*($|\\+))")
    private val SINGLE_LETTER_REGEX = Regex("^[a-zA-Z]$")
    private val KEY_LETTER_TOKEN_REGEX = Regex("^key([a-z])$", RegexOption.IGNORE_CASE)
    private val SINGLE_DIGIT_REGEX = Regex("^[0-9]$")
    private val DIGIT_TOKEN_REGEX = Regex("^digit([0-9])$", RegexOption.IGNORE_CASE)
    private val FUNCTION_KEY_REGEX = Regex("^f([1-9]|1[0-9]|2[0-4])$", RegexOption.IGNORE_CASE)
    private val NUMPAD_DIGIT_REGEX = Regex("^(?:numpad|num)([0-9])$", RegexOption.IGNORE_CASE)
    private val SUMMARY_KEY_LETTER_REGEX = Regex("^Key[A-Z]$")
    private val SUMMARY_DIGIT_REGEX = Regex("^Digit[0-9]$")
    private val SUMMARY_NUMPAD_DIGIT_REGEX = Regex("^Numpad[0-9]$")
    private val LINE_SPLIT_REGEX = Regex("\\r?\\n")
    private val TEXT_STEP_PREFIX_REGEX = Regex("^text\\s*:", RegexOption.IGNORE_CASE)

    private val KEY_EXPRESSION_ALIASES: Map<String, String> = mapOf(
        // Modifiers
        "ctrl" to "ControlLeft",
        "control" to "ControlLeft",
        "lctrl" to "ControlLeft",
        "ctrlleft" to "ControlLeft",
        "controlleft" to "ControlLeft",
        "rctrl" to "ControlRight",
        "ctrlright" to "ControlRight",
        "controlright" to "ControlRight",
        "shift" to "ShiftLeft",
        "lshift" to "ShiftLeft",
        "shiftleft" to "ShiftLeft",
        "rshift" to "ShiftRight",
        "shiftright" to "ShiftRight",
        "alt" to "AltLeft",
        "option" to "AltLeft",
        "opt" to "AltLeft",
        "lalt" to "AltLeft",
        "altleft" to "AltLeft",
        "ralt" to "AltRight",
        "altgr" to "AltRight",
        "altgraph" to "AltRight",
        "altright" to "AltRight",
        "win" to "MetaLeft",
        "meta" to "MetaLeft",
        "cmd" to "MetaLeft",
        "command" to "MetaLeft",
        "super" to "MetaLeft",
        "lwin" to "MetaLeft",
        "lmeta" to "MetaLeft",
        "metaleft" to "MetaLeft",
        "osleft" to "MetaLeft",
        "rwin" to "MetaRight",
        "rmeta" to "MetaRight",
        "metaright" to "MetaRight",
        "osright" to "MetaRight",
        "menu" to "ContextMenu",
        "apps" to "ContextMenu",
        "contextmenu" to "ContextMenu",

        // Editing, control & navigation
        "esc" to "Escape",
        "escape" to "Escape",
        "tab" to "Tab",
        "enter" to "Enter",
        "return" to "Enter",
        "ret" to "Enter",
        "space" to "Space",
        "spacebar" to "Space",
        "spc" to "Space",
        "backspace" to "Backspace",
        "bksp" to "Backspace",
        "bs" to "Backspace",
        "⌫" to "Backspace",
        "del" to "Delete",
        "delete" to "Delete",
        "ins" to "Insert",
        "insert" to "Insert",
        "home" to "Home",
        "end" to "End",
        "pgup" to "PageUp",
        "pageup" to "PageUp",
        "pgdn" to "PageDown",
        "pgdown" to "PageDown",
        "pagedown" to "PageDown",
        "up" to "ArrowUp",
        "arrowup" to "ArrowUp",
        "↑" to "ArrowUp",
        "down" to "ArrowDown",
        "arrowdown" to "ArrowDown",
        "↓" to "ArrowDown",
        "left" to "ArrowLeft",
        "arrowleft" to "ArrowLeft",
        "←" to "ArrowLeft",
        "right" to "ArrowRight",
        "arrowright" to "ArrowRight",
        "→" to "ArrowRight",
        "caps" to "CapsLock",
        "capslock" to "CapsLock",
        "prtsc" to "PrintScreen",
        "prtscr" to "PrintScreen",
        "printscreen" to "PrintScreen",
        "print" to "PrintScreen",
        "sysrq" to "PrintScreen",
        "scrolllock" to "ScrollLock",
        "scrlk" to "ScrollLock",
        "pause" to "Pause",
        "break" to "Pause",
        "numlock" to "NumLock",
        "numlk" to "NumLock",

        // Punctuation
        "`" to "Backquote",
        "~" to "Backquote",
        "backquote" to "Backquote",
        "grave" to "Backquote",
        "tilde" to "Backquote",
        "-" to "Minus",
        "minus" to "Minus",
        "dash" to "Minus",
        "=" to "Equal",
        "equal" to "Equal",
        "plus" to "Equal",
        "[" to "BracketLeft",
        "bracketleft" to "BracketLeft",
        "]" to "BracketRight",
        "bracketright" to "BracketRight",
        "\\" to "Backslash",
        "backslash" to "Backslash",
        ";" to "Semicolon",
        "semicolon" to "Semicolon",
        "'" to "Quote",
        "quote" to "Quote",
        "," to "Comma",
        "comma" to "Comma",
        "." to "Period",
        "period" to "Period",
        "dot" to "Period",
        "/" to "Slash",
        "slash" to "Slash",

        // Numpad operators & enter
        "numpadadd" to "NumpadAdd",
        "numadd" to "NumpadAdd",
        "numpadsubtract" to "NumpadSubtract",
        "numsub" to "NumpadSubtract",
        "num-" to "NumpadSubtract",
        "numpadmultiply" to "NumpadMultiply",
        "nummul" to "NumpadMultiply",
        "num*" to "NumpadMultiply",
        "numpaddivide" to "NumpadDivide",
        "numdiv" to "NumpadDivide",
        "num/" to "NumpadDivide",
        "numpaddecimal" to "NumpadDecimal",
        "numdec" to "NumpadDecimal",
        "num." to "NumpadDecimal",
        "numpadenter" to "NumpadEnter",
        "numenter" to "NumpadEnter",
    )

    private val CODE_DISPLAY_LABELS: Map<String, String> = mapOf(
        "ControlLeft" to "Ctrl",
        "ControlRight" to "RCtrl",
        "ShiftLeft" to "Shift",
        "ShiftRight" to "RShift",
        "AltLeft" to "Alt",
        "AltRight" to "AltGr",
        "MetaLeft" to "Win",
        "MetaRight" to "RWin",
        "ContextMenu" to "Menu",
        "Escape" to "Esc",
        "Backspace" to "Backspace",
        "Delete" to "Del",
        "Insert" to "Ins",
        "PageUp" to "PgUp",
        "PageDown" to "PgDn",
        "PrintScreen" to "PrtSc",
        "CapsLock" to "Caps",
        "ArrowUp" to "↑",
        "ArrowDown" to "↓",
        "ArrowLeft" to "←",
        "ArrowRight" to "→",
        "Backquote" to "`",
        "Minus" to "-",
        "Equal" to "=",
        "BracketLeft" to "[",
        "BracketRight" to "]",
        "Backslash" to "\\",
        "Semicolon" to ";",
        "Quote" to "'",
        "Comma" to ",",
        "Period" to ".",
        "Slash" to "/",
        "NumpadAdd" to "Num+",
        "NumpadSubtract" to "Num-",
        "NumpadMultiply" to "Num*",
        "NumpadDivide" to "Num/",
        "NumpadDecimal" to "Num.",
        "NumpadEnter" to "NumEnter",
    )

    /** Returns the 8 built-in remote shortcuts plus the built-in multi-step example macro. */
    fun createDefaultNamedShortcuts(): List<NamedRemoteShortcut> = listOf(
        NamedRemoteShortcut(
            id = "builtin-copy",
            name = "复制",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("ControlLeft", "KeyC"),
            builtin = true,
        ),
        NamedRemoteShortcut(
            id = "builtin-paste",
            name = "粘贴",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("ControlLeft", "KeyV"),
            builtin = true,
        ),
        NamedRemoteShortcut(
            id = "builtin-undo",
            name = "撤销",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("ControlLeft", "KeyZ"),
            builtin = true,
        ),
        NamedRemoteShortcut(
            id = "builtin-select-all",
            name = "全选",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("ControlLeft", "KeyA"),
            builtin = true,
        ),
        NamedRemoteShortcut(
            id = "builtin-alt-tab",
            name = "切换窗口",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("AltLeft", "Tab"),
            builtin = true,
        ),
        NamedRemoteShortcut(
            id = "builtin-close",
            name = "关闭窗口",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("AltLeft", "F4"),
            builtin = true,
        ),
        NamedRemoteShortcut(
            id = "builtin-task-mgr",
            name = "任务管理器",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("ControlLeft", "ShiftLeft", "Escape"),
            builtin = true,
        ),
        NamedRemoteShortcut(
            id = "builtin-screenshot",
            name = "系统截图",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("MetaLeft", "ShiftLeft", "KeyS"),
            builtin = true,
        ),
        NamedRemoteShortcut(
            id = "builtin-macro-copy-all",
            name = "全选并复制（宏）",
            kind = NamedShortcutKind.MACRO,
            steps = listOf(
                MacroStep.Shortcut(codes = listOf("ControlLeft", "KeyA"), delayMs = 80),
                MacroStep.Shortcut(codes = listOf("ControlLeft", "KeyC"), delayMs = 0),
            ),
            builtin = true,
        ),
    )

    /**
     * Parses a human-friendly shortcut expression (e.g. `Ctrl+Shift+S`, `Alt+F4`, `Win+D`, `Num+`)
     * or raw W3C `KeyboardEvent.code` sequence into canonical Web key codes.
     * Returns an empty list if empty or if any token is unrecognized.
     */
    fun parseKeyCodesExpression(expr: String): List<String> {
        val trimmed = expr.trim()
        if (trimmed.isEmpty()) return emptyList()

        val withNumpadPlus = NUMPAD_PLUS_REGEX.replace(trimmed, "NumpadAdd")
        val normalized = STANDALONE_PLUS_REGEX.replace(withNumpadPlus) { match ->
            "${match.groupValues[1]}Equal"
        }

        val rawParts = normalized.split('+')
        val seen = HashSet<String>(rawParts.size)
        val result = ArrayList<String>(rawParts.size)

        for (part in rawParts) {
            val code = parseSingleKeyToken(part) ?: return emptyList()
            if (seen.add(code)) {
                result.add(code)
            }
        }
        return result
    }

    /** Formats canonical Web `KeyboardEvent.code`s into a compact display summary (e.g. `Ctrl+C`). */
    fun formatKeyCodesSummary(codes: List<String>): String {
        if (codes.isEmpty()) return ""
        return codes.joinToString("+") { code ->
            CODE_DISPLAY_LABELS[code]
                ?: when {
                    SUMMARY_KEY_LETTER_REGEX.matches(code) -> code.substring(3)
                    SUMMARY_DIGIT_REGEX.matches(code) -> code.substring(5)
                    SUMMARY_NUMPAD_DIGIT_REGEX.matches(code) -> "Num${code.substring(6)}"
                    else -> code
                }
        }
    }

    /**
     * Serializes macro steps into editable multiline text (`Ctrl+A | 80`, `text:hello | 50`, `Enter | 0`).
     */
    fun serializeMacroStepsToLines(steps: List<MacroStep>): String {
        if (steps.isEmpty()) return "Ctrl+A | 80\nCtrl+C | 0"
        return steps.joinToString("\n") { step ->
            when (step) {
                is MacroStep.Text -> "text:${step.text} | ${step.delayMs}"
                is MacroStep.Key -> "${formatKeyCodesSummary(listOf(step.code))} | ${step.delayMs}"
                is MacroStep.Shortcut -> "${formatKeyCodesSummary(step.codes)} | ${step.delayMs}"
            }
        }
    }

    /**
     * Parses editable multiline macro text into validated [MacroStep] entries.
     * Supports `Ctrl+A | 80`, `text:hello | 50`, `Enter | 0`, and omitted delay (defaults to `80` ms).
     */
    fun parseMacroLines(raw: String): Result<List<MacroStep>> {
        val lines = raw.split(LINE_SPLIT_REGEX)
            .map { it.trim() }
            .filter { it.isNotEmpty() }

        if (lines.isEmpty()) {
            return Result.failure(
                IllegalArgumentException("请至少填写一步宏动作（每行一步，格式：按键组合 | 延迟毫秒）"),
            )
        }

        val steps = ArrayList<MacroStep>(minOf(lines.size, MAX_MACRO_STEPS))
        for ((index, line) in lines.withIndex()) {
            val parts = line.split('|', limit = 2)
            val exprPart = parts[0].trim()
            val delayPart = parts.getOrNull(1)?.trim()

            val delayMs = if (!delayPart.isNullOrEmpty()) {
                val parsed = delayPart.toDoubleOrNull()
                if (parsed != null && parsed.isFinite()) {
                    clampDelayMs(parsed.roundToInt())
                } else {
                    DEFAULT_MACRO_STEP_DELAY_MS
                }
            } else {
                DEFAULT_MACRO_STEP_DELAY_MS
            }

            if (TEXT_STEP_PREFIX_REGEX.containsMatchIn(exprPart)) {
                val text = TEXT_STEP_PREFIX_REGEX.replaceFirst(exprPart, "").trim()
                if (text.isEmpty()) {
                    return Result.failure(
                        IllegalArgumentException("第 ${index + 1} 行文本步骤内容不能为空"),
                    )
                }
                steps.add(MacroStep.Text(text = text, delayMs = delayMs))
                continue
            }

            val codes = parseKeyCodesExpression(exprPart)
            if (codes.isEmpty()) {
                return Result.failure(
                    IllegalArgumentException("第 ${index + 1} 行无法识别按键表达式「$exprPart」"),
                )
            }

            if (codes.size == 1) {
                steps.add(MacroStep.Key(code = codes[0], delayMs = delayMs))
            } else {
                steps.add(MacroStep.Shortcut(codes = codes.take(MAX_SHORTCUT_CODES), delayMs = delayMs))
            }
        }

        return Result.success(steps.take(MAX_MACRO_STEPS))
    }

    /** Validates and sanitizes a [NamedRemoteShortcut], returning `null` if invalid or empty. */
    fun sanitizeNamedShortcut(draft: NamedRemoteShortcut): NamedRemoteShortcut? {
        val id = draft.id.trim()
        if (id.isEmpty()) return null

        val name = draft.name.trim().take(MAX_SHORTCUT_NAME_LENGTH)
        if (name.isEmpty()) return null

        return when (draft.kind) {
            NamedShortcutKind.SHORTCUT -> {
                val codes = sanitizeCodeList(draft.codes, MAX_SHORTCUT_CODES)
                if (codes.isEmpty()) return null
                NamedRemoteShortcut(
                    id = id,
                    name = name,
                    kind = NamedShortcutKind.SHORTCUT,
                    codes = codes,
                    steps = emptyList(),
                    builtin = draft.builtin,
                )
            }

            NamedShortcutKind.MACRO -> {
                val steps = ArrayList<MacroStep>(minOf(draft.steps.size, MAX_MACRO_STEPS))
                for (rawStep in draft.steps) {
                    val sanitizedStep = sanitizeMacroStep(rawStep) ?: continue
                    steps.add(sanitizedStep)
                    if (steps.size >= MAX_MACRO_STEPS) break
                }
                if (steps.isEmpty()) return null
                NamedRemoteShortcut(
                    id = id,
                    name = name,
                    kind = NamedShortcutKind.MACRO,
                    codes = emptyList(),
                    steps = steps,
                    builtin = draft.builtin,
                )
            }
        }
    }

    /** Inserts or updates a shortcut/macro by `id`, enforcing validation and [MAX_NAMED_SHORTCUTS]. */
    fun upsertNamedShortcut(
        items: List<NamedRemoteShortcut>,
        draft: NamedRemoteShortcut,
    ): Result<List<NamedRemoteShortcut>> {
        if (draft.id.trim().isEmpty()) {
            return Result.failure(IllegalArgumentException("快捷键标识不能为空"))
        }
        if (draft.name.trim().isEmpty()) {
            return Result.failure(IllegalArgumentException("快捷键名称不能为空"))
        }

        val sanitized = sanitizeNamedShortcut(draft)
            ?: return Result.failure(
                IllegalArgumentException(
                    if (draft.kind == NamedShortcutKind.MACRO) {
                        "宏至少需要包含一个有效步骤"
                    } else {
                        "请至少设置一个有效按键"
                    },
                ),
            )

        val existingIndex = items.indexOfFirst { it.id == sanitized.id }
        if (existingIndex >= 0) {
            val next = items.mapIndexed { idx, existing ->
                if (idx == existingIndex) sanitized else existing
            }
            return Result.success(next)
        }

        if (items.size >= MAX_NAMED_SHORTCUTS) {
            return Result.failure(
                IllegalArgumentException("最多支持保存 $MAX_NAMED_SHORTCUTS 个命名快捷键与宏"),
            )
        }

        return Result.success(items + sanitized)
    }

    /** Deletes the shortcut/macro matching [id], returning a new immutable list. */
    fun deleteNamedShortcut(
        items: List<NamedRemoteShortcut>,
        id: String,
    ): List<NamedRemoteShortcut> = items.filter { it.id != id }

    /**
     * Executes a single shortcut or sequential multi-step macro.
     *
     * Checks coroutine cancellation before/after every step and delay; if cancelled mid-execution,
     * guarantees [MacroCallbacks.releaseAllKeys] is invoked before rethrowing [CancellationException].
     */
    suspend fun executeNamedShortcut(
        item: NamedRemoteShortcut,
        callbacks: MacroCallbacks,
        delayFn: suspend (Long) -> Unit = { delay(it) },
    ): MacroExecutionResult {
        return try {
            currentCoroutineContext().ensureActive()

            if (item.kind == NamedShortcutKind.SHORTCUT) {
                val codes = sanitizeCodeList(item.codes, MAX_SHORTCUT_CODES)
                if (codes.isEmpty()) {
                    return MacroExecutionResult(completed = false, stepsExecuted = 0)
                }
                callbacks.sendShortcut(codes)
                return MacroExecutionResult(completed = true, stepsExecuted = 1)
            }

            var stepsExecuted = 0
            for (step in item.steps) {
                currentCoroutineContext().ensureActive()

                when (step) {
                    is MacroStep.Key -> {
                        val code = step.code.trim()
                        if (code.isNotEmpty()) {
                            callbacks.sendKey(code, true)
                            callbacks.sendKey(code, false)
                            stepsExecuted += 1
                        }
                    }

                    is MacroStep.Shortcut -> {
                        val codes = sanitizeCodeList(step.codes, MAX_SHORTCUT_CODES)
                        if (codes.isNotEmpty()) {
                            callbacks.sendShortcut(codes)
                            stepsExecuted += 1
                        }
                    }

                    is MacroStep.Text -> {
                        if (step.text.isNotEmpty()) {
                            callbacks.sendText(step.text)
                            stepsExecuted += 1
                        }
                    }
                }

                currentCoroutineContext().ensureActive()

                val delayMs = clampDelayMs(step.delayMs)
                if (delayMs > 0) {
                    delayFn(delayMs.toLong())
                    currentCoroutineContext().ensureActive()
                }
            }

            MacroExecutionResult(completed = true, stepsExecuted = stepsExecuted)
        } catch (e: CancellationException) {
            callbacks.releaseAllKeys()
            throw e
        }
    }

    /**
     * Pure-Kotlin JSON serialization for named shortcuts & macros (JVM-test-safe and wire-compatible
     * with Telekin Web's `telekin.namedShortcuts.v1` schema).
     */
    fun encodeNamedShortcutsJson(items: List<NamedRemoteShortcut>): String {
        val cleaned = sanitizeNamedShortcutList(items)
        val payload = cleaned.map { itemToMap(it) }
        return PureJson.stringify(payload, prettyIndent = 0)
    }

    /**
     * Pure-Kotlin JSON deserialization for named shortcuts & macros.
     * Returns `null` if raw input is null/blank/corrupt or non-empty with zero valid entries;
     * returns an empty list if raw input is an explicit empty JSON array `[]`.
     */
    fun decodeNamedShortcutsJson(raw: String?): List<NamedRemoteShortcut>? {
        if (raw.isNullOrBlank()) return null
        val parsed = try {
            PureJson.parse(raw)
        } catch (_: Exception) {
            return null
        }
        val array = parsed as? List<*> ?: return null
        if (array.isEmpty()) return emptyList()

        val seenIds = HashSet<String>()
        val cleaned = ArrayList<NamedRemoteShortcut>()
        for (entry in array) {
            val item = parseShortcutFromAny(entry) ?: continue
            if (seenIds.add(item.id)) {
                cleaned.add(item)
                if (cleaned.size >= MAX_NAMED_SHORTCUTS) break
            }
        }
        return cleaned.takeIf { it.isNotEmpty() }
    }

    private fun clampDelayMs(value: Int): Int = value.coerceIn(0, MAX_MACRO_STEP_DELAY_MS)

    private fun sanitizeCodeList(raw: List<String>, maxLen: Int): List<String> {
        val seen = HashSet<String>()
        val codes = ArrayList<String>()
        for (entry in raw) {
            val trimmed = entry.trim()
            if (trimmed.isEmpty() || !seen.add(trimmed)) continue
            codes.add(trimmed)
            if (codes.size >= maxLen) break
        }
        return codes
    }

    private fun sanitizeMacroStep(step: MacroStep): MacroStep? {
        val delayMs = clampDelayMs(step.delayMs)
        return when (step) {
            is MacroStep.Shortcut -> {
                val codes = sanitizeCodeList(step.codes, MAX_SHORTCUT_CODES)
                if (codes.isEmpty()) null else MacroStep.Shortcut(codes = codes, delayMs = delayMs)
            }

            is MacroStep.Key -> {
                val code = step.code.trim()
                if (code.isEmpty()) null else MacroStep.Key(code = code, delayMs = delayMs)
            }

            is MacroStep.Text -> {
                if (step.text.isEmpty()) null else MacroStep.Text(text = step.text, delayMs = delayMs)
            }
        }
    }

    private fun sanitizeNamedShortcutList(raw: List<NamedRemoteShortcut>): List<NamedRemoteShortcut> {
        val seenIds = HashSet<String>()
        val cleaned = ArrayList<NamedRemoteShortcut>()
        for (entry in raw) {
            val sanitized = sanitizeNamedShortcut(entry) ?: continue
            if (seenIds.add(sanitized.id)) {
                cleaned.add(sanitized)
                if (cleaned.size >= MAX_NAMED_SHORTCUTS) break
            }
        }
        return cleaned
    }

    private fun parseSingleKeyToken(rawToken: String): String? {
        val trimmed = rawToken.trim()
        if (trimmed.isEmpty()) return null

        val lower = trimmed.lowercase(Locale.ROOT)
        KEY_EXPRESSION_ALIASES[lower]?.let { return it }

        if (SINGLE_LETTER_REGEX.matches(trimmed)) {
            return "Key${trimmed.uppercase(Locale.ROOT)}"
        }
        KEY_LETTER_TOKEN_REGEX.matchEntire(trimmed)?.let { match ->
            return "Key${match.groupValues[1].uppercase(Locale.ROOT)}"
        }

        if (SINGLE_DIGIT_REGEX.matches(trimmed)) {
            return "Digit$trimmed"
        }
        DIGIT_TOKEN_REGEX.matchEntire(trimmed)?.let { match ->
            return "Digit${match.groupValues[1]}"
        }

        FUNCTION_KEY_REGEX.matchEntire(trimmed)?.let { match ->
            return "F${match.groupValues[1]}"
        }

        NUMPAD_DIGIT_REGEX.matchEntire(trimmed)?.let { match ->
            return "Numpad${match.groupValues[1]}"
        }

        return null
    }

    private fun itemToMap(item: NamedRemoteShortcut): Map<String, Any?> {
        val map = linkedMapOf<String, Any?>(
            "id" to item.id,
            "name" to item.name,
            "kind" to item.kind.wireValue,
        )
        when (item.kind) {
            NamedShortcutKind.SHORTCUT -> map["codes"] = item.codes
            NamedShortcutKind.MACRO -> map["steps"] = item.steps.map { stepToMap(it) }
        }
        if (item.builtin) {
            map["builtin"] = true
        }
        return map
    }

    private fun stepToMap(step: MacroStep): Map<String, Any?> = when (step) {
        is MacroStep.Shortcut -> linkedMapOf(
            "kind" to "shortcut",
            "codes" to step.codes,
            "delayMs" to step.delayMs,
        )

        is MacroStep.Key -> linkedMapOf(
            "kind" to "key",
            "code" to step.code,
            "delayMs" to step.delayMs,
        )

        is MacroStep.Text -> linkedMapOf(
            "kind" to "text",
            "text" to step.text,
            "delayMs" to step.delayMs,
        )
    }

    private fun parseShortcutFromAny(raw: Any?): NamedRemoteShortcut? {
        @Suppress("UNCHECKED_CAST")
        val map = raw as? Map<String, Any?> ?: return null
        val id = map["id"] as? String ?: return null
        val name = map["name"] as? String ?: return null
        val kind = NamedShortcutKind.fromWire(map["kind"] as? String) ?: return null
        val builtin = map["builtin"] as? Boolean ?: false

        return when (kind) {
            NamedShortcutKind.SHORTCUT -> {
                val rawCodes = map["codes"] as? List<*> ?: return null
                val codes = rawCodes.mapNotNull { it as? String }
                sanitizeNamedShortcut(
                    NamedRemoteShortcut(
                        id = id,
                        name = name,
                        kind = NamedShortcutKind.SHORTCUT,
                        codes = codes,
                        builtin = builtin,
                    ),
                )
            }

            NamedShortcutKind.MACRO -> {
                val rawSteps = map["steps"] as? List<*> ?: return null
                val steps = rawSteps.mapNotNull { parseStepFromAny(it) }
                sanitizeNamedShortcut(
                    NamedRemoteShortcut(
                        id = id,
                        name = name,
                        kind = NamedShortcutKind.MACRO,
                        steps = steps,
                        builtin = builtin,
                    ),
                )
            }
        }
    }

    private fun parseStepFromAny(raw: Any?): MacroStep? {
        @Suppress("UNCHECKED_CAST")
        val map = raw as? Map<String, Any?> ?: return null
        val kind = (map["kind"] as? String)?.trim()?.lowercase(Locale.ROOT) ?: return null
        val delayMs = (map["delayMs"] as? Number)?.toDouble()
            ?.takeIf { it.isFinite() }
            ?.roundToInt()
            ?.let { clampDelayMs(it) }
            ?: 0

        return when (kind) {
            "shortcut" -> {
                val rawCodes = map["codes"] as? List<*> ?: return null
                val codes = rawCodes.mapNotNull { it as? String }
                MacroStep.Shortcut(codes = codes, delayMs = delayMs)
            }

            "key" -> {
                val code = map["code"] as? String ?: return null
                MacroStep.Key(code = code, delayMs = delayMs)
            }

            "text" -> {
                val text = map["text"] as? String ?: return null
                MacroStep.Text(text = text, delayMs = delayMs)
            }

            else -> null
        }
    }
}
