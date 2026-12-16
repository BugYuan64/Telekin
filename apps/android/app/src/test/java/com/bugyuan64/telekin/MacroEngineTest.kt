package com.bugyuan64.telekin

import com.bugyuan64.telekin.input.MacroCallbacks
import com.bugyuan64.telekin.input.MacroEngine
import com.bugyuan64.telekin.input.MacroExecutionResult
import com.bugyuan64.telekin.input.MacroStep
import com.bugyuan64.telekin.input.NamedRemoteShortcut
import com.bugyuan64.telekin.input.NamedShortcutKind
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MacroEngineTest {

    @Test
    fun parseKeyCodesExpressionSupportsCommonShortcutsAndAliases() {
        assertEquals(
            listOf("ControlLeft", "ShiftLeft", "KeyS"),
            MacroEngine.parseKeyCodesExpression("Ctrl+Shift+S"),
        )
        assertEquals(
            listOf("AltLeft", "F4"),
            MacroEngine.parseKeyCodesExpression("Alt+F4"),
        )
        assertEquals(
            listOf("MetaLeft", "KeyD"),
            MacroEngine.parseKeyCodesExpression("Win+D"),
        )
        assertEquals(
            listOf("Space"),
            MacroEngine.parseKeyCodesExpression("Space"),
        )
        assertEquals(
            listOf("F1", "F24"),
            MacroEngine.parseKeyCodesExpression("F1+F24"),
        )
        assertEquals(
            listOf("ControlLeft", "NumpadAdd"),
            MacroEngine.parseKeyCodesExpression("Ctrl+Num+"),
        )
        assertEquals(
            listOf("ControlLeft", "Equal"),
            MacroEngine.parseKeyCodesExpression("Ctrl++"),
        )
        assertEquals(
            listOf("KeyA", "Digit0", "Numpad5"),
            MacroEngine.parseKeyCodesExpression("KeyA+Digit0+Num5"),
        )
        // Deduplicates repeated keys in order
        assertEquals(
            listOf("ControlLeft", "KeyC"),
            MacroEngine.parseKeyCodesExpression("ctrl + ControlLeft + c"),
        )
        // Rejects empty or unrecognized tokens
        assertEquals(emptyList<String>(), MacroEngine.parseKeyCodesExpression(""))
        assertEquals(emptyList<String>(), MacroEngine.parseKeyCodesExpression("   "))
        assertEquals(emptyList<String>(), MacroEngine.parseKeyCodesExpression("Ctrl+NotAKey"))
        assertEquals(emptyList<String>(), MacroEngine.parseKeyCodesExpression("F25"))
    }

    @Test
    fun formatKeyCodesSummaryProducesCompactLabels() {
        assertEquals("Ctrl+C", MacroEngine.formatKeyCodesSummary(listOf("ControlLeft", "KeyC")))
        assertEquals(
            "Ctrl+Shift+Esc",
            MacroEngine.formatKeyCodesSummary(listOf("ControlLeft", "ShiftLeft", "Escape")),
        )
        assertEquals(
            "Win+3+Num7+Num+",
            MacroEngine.formatKeyCodesSummary(listOf("MetaLeft", "Digit3", "Numpad7", "NumpadAdd")),
        )
        assertEquals("", MacroEngine.formatKeyCodesSummary(emptyList()))
    }

    @Test
    fun parseAndSerializeMacroLinesRoundtrip() {
        val raw = """
            Ctrl+A | 80
            text:hello world | 50
            Enter | 0
            Space
        """.trimIndent()

        val parsed = MacroEngine.parseMacroLines(raw)
        assertTrue(parsed.isSuccess)
        val steps = parsed.getOrThrow()
        assertEquals(
            listOf(
                MacroStep.Shortcut(codes = listOf("ControlLeft", "KeyA"), delayMs = 80),
                MacroStep.Text(text = "hello world", delayMs = 50),
                MacroStep.Key(code = "Enter", delayMs = 0),
                MacroStep.Key(code = "Space", delayMs = 80),
            ),
            steps,
        )

        val serialized = MacroEngine.serializeMacroStepsToLines(steps)
        assertEquals(
            "Ctrl+A | 80\ntext:hello world | 50\nEnter | 0\nSpace | 80",
            serialized,
        )
        assertEquals(steps, MacroEngine.parseMacroLines(serialized).getOrThrow())

        // Delay clamping
        val clamped = MacroEngine.parseMacroLines("Enter | 9999\nTab | -20").getOrThrow()
        assertEquals(MacroEngine.MAX_MACRO_STEP_DELAY_MS, clamped[0].delayMs)
        assertEquals(0, clamped[1].delayMs)

        // Error cases
        assertTrue(MacroEngine.parseMacroLines("   \n  ").isFailure)
        assertTrue(MacroEngine.parseMacroLines("text:   | 50").isFailure)
        assertTrue(MacroEngine.parseMacroLines("Ctrl+UnknownKey | 50").isFailure)
    }

    @Test
    fun defaultNamedShortcutsContainBuiltinsAndExampleMacro() {
        val defaults = MacroEngine.createDefaultNamedShortcuts()
        assertEquals(9, defaults.size)
        assertEquals(defaults.size, defaults.map { it.id }.toSet().size)
        assertTrue(defaults.all { it.builtin })
        assertEquals(8, defaults.count { it.kind == NamedShortcutKind.SHORTCUT })
        assertEquals(1, defaults.count { it.kind == NamedShortcutKind.MACRO })

        for (item in defaults) {
            assertEquals(item, MacroEngine.sanitizeNamedShortcut(item))
        }
    }

    @Test
    fun upsertAndDeleteRespectValidationAndMaxShortcutsLimit() {
        val fullList = (1..MacroEngine.MAX_NAMED_SHORTCUTS).map { idx ->
            NamedRemoteShortcut(
                id = "sc-$idx",
                name = "Shortcut $idx",
                kind = NamedShortcutKind.SHORTCUT,
                codes = listOf("ControlLeft", "KeyC"),
            )
        }

        // Inserting a 41st item fails
        val overflow = MacroEngine.upsertNamedShortcut(
            fullList,
            NamedRemoteShortcut(
                id = "sc-overflow",
                name = "Overflow",
                kind = NamedShortcutKind.SHORTCUT,
                codes = listOf("AltLeft", "F4"),
            ),
        )
        assertTrue(overflow.isFailure)

        // Updating an existing item at capacity succeeds and sanitizes
        val longName = "A".repeat(50)
        val updated = MacroEngine.upsertNamedShortcut(
            fullList,
            NamedRemoteShortcut(
                id = "sc-1",
                name = longName,
                kind = NamedShortcutKind.SHORTCUT,
                codes = listOf("KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG"),
            ),
        )
        assertTrue(updated.isSuccess)
        val updatedItem = updated.getOrThrow().first { it.id == "sc-1" }
        assertEquals(MacroEngine.MAX_SHORTCUT_NAME_LENGTH, updatedItem.name.length)
        assertEquals(MacroEngine.MAX_SHORTCUT_CODES, updatedItem.codes.size)

        // Rejects empty name or empty steps
        assertTrue(
            MacroEngine.upsertNamedShortcut(
                emptyList(),
                NamedRemoteShortcut(id = "x", name = "  ", kind = NamedShortcutKind.SHORTCUT, codes = listOf("Space")),
            ).isFailure,
        )
        assertTrue(
            MacroEngine.upsertNamedShortcut(
                emptyList(),
                NamedRemoteShortcut(id = "m", name = "Empty Macro", kind = NamedShortcutKind.MACRO, steps = emptyList()),
            ).isFailure,
        )

        // Delete removes target without mutating original list
        val afterDelete = MacroEngine.deleteNamedShortcut(fullList, "sc-1")
        assertEquals(MacroEngine.MAX_NAMED_SHORTCUTS - 1, afterDelete.size)
        assertFalse(afterDelete.any { it.id == "sc-1" })
        assertEquals(MacroEngine.MAX_NAMED_SHORTCUTS, fullList.size)
    }

    @Test
    fun pureJsonRoundtripsNamedShortcutsAndMacros() {
        val original = MacroEngine.createDefaultNamedShortcuts() + NamedRemoteShortcut(
            id = "custom-macro-1",
            name = "输入\"测试\"并确认",
            kind = NamedShortcutKind.MACRO,
            steps = listOf(
                MacroStep.Shortcut(codes = listOf("ControlLeft", "KeyA"), delayMs = 40),
                MacroStep.Text(text = "line1\n\"quoted\"", delayMs = 60),
                MacroStep.Key(code = "Enter", delayMs = 0),
            ),
            builtin = false,
        )

        val json = MacroEngine.encodeNamedShortcutsJson(original)
        val decoded = MacroEngine.decodeNamedShortcutsJson(json)
        assertNotNull(decoded)
        assertEquals(original, decoded)

        assertEquals(emptyList<NamedRemoteShortcut>(), MacroEngine.decodeNamedShortcutsJson("[]"))
        assertNull(MacroEngine.decodeNamedShortcutsJson("{broken json"))
        assertNull(MacroEngine.decodeNamedShortcutsJson(""))
    }

    @Test
    fun executeNamedShortcutRunsShortcutAndMacroSequentially() = runTest {
        val events = mutableListOf<String>()
        val delays = mutableListOf<Long>()
        var releaseCount = 0

        val callbacks = object : MacroCallbacks {
            override fun sendKey(code: String, pressed: Boolean) {
                events += "key:$code:${if (pressed) "dn" else "up"}"
            }

            override fun sendShortcut(codes: List<String>) {
                events += "sc:${codes.joinToString("+")}"
            }

            override fun sendText(text: String) {
                events += "txt:$text"
            }

            override fun releaseAllKeys() {
                releaseCount += 1
            }
        }

        val shortcut = NamedRemoteShortcut(
            id = "sc-copy",
            name = "复制",
            kind = NamedShortcutKind.SHORTCUT,
            codes = listOf("ControlLeft", "KeyC"),
        )
        val shortcutRes = MacroEngine.executeNamedShortcut(shortcut, callbacks) { ms -> delays += ms }
        assertEquals(MacroExecutionResult(completed = true, stepsExecuted = 1), shortcutRes)
        assertEquals(listOf("sc:ControlLeft+KeyC"), events)
        assertEquals(0, releaseCount)

        events.clear()
        val macro = NamedRemoteShortcut(
            id = "macro-test",
            name = "测试宏",
            kind = NamedShortcutKind.MACRO,
            steps = listOf(
                MacroStep.Shortcut(codes = listOf("ControlLeft", "KeyA"), delayMs = 20),
                MacroStep.Text(text = "hello", delayMs = 35),
                MacroStep.Key(code = "Enter", delayMs = 0),
            ),
        )
        val macroRes = MacroEngine.executeNamedShortcut(macro, callbacks) { ms -> delays += ms }
        assertEquals(MacroExecutionResult(completed = true, stepsExecuted = 3), macroRes)
        assertEquals(
            listOf("sc:ControlLeft+KeyA", "txt:hello", "key:Enter:dn", "key:Enter:up"),
            events,
        )
        assertEquals(listOf(20L, 35L), delays)
        assertEquals(0, releaseCount)
    }

    @Test
    fun executeNamedShortcutCallsReleaseAllKeysOnMidMacroCancellation() = runTest {
        val events = mutableListOf<String>()
        var releaseCount = 0
        val waitingInDelay = CompletableDeferred<Unit>()
        val neverResume = CompletableDeferred<Unit>()
        var caughtCancellation = false

        val callbacks = object : MacroCallbacks {
            override fun sendKey(code: String, pressed: Boolean) {
                events += "key:$code:${if (pressed) "dn" else "up"}"
            }

            override fun sendShortcut(codes: List<String>) {
                events += "sc:${codes.joinToString("+")}"
            }

            override fun sendText(text: String) {
                events += "txt:$text"
            }

            override fun releaseAllKeys() {
                releaseCount += 1
            }
        }

        val macro = NamedRemoteShortcut(
            id = "macro-cancel",
            name = "可取消宏",
            kind = NamedShortcutKind.MACRO,
            steps = listOf(
                MacroStep.Shortcut(codes = listOf("ControlLeft", "KeyA"), delayMs = 100),
                MacroStep.Text(text = "should-not-run", delayMs = 50),
                MacroStep.Key(code = "Enter", delayMs = 0),
            ),
        )

        val job = launch {
            try {
                MacroEngine.executeNamedShortcut(macro, callbacks) {
                    waitingInDelay.complete(Unit)
                    neverResume.await()
                }
            } catch (e: CancellationException) {
                caughtCancellation = true
                throw e
            }
        }

        waitingInDelay.await()
        job.cancel()
        job.join()

        assertTrue("Expected CancellationException to propagate", caughtCancellation)
        assertEquals(1, releaseCount)
        assertEquals(listOf("sc:ControlLeft+KeyA"), events)
    }
}
