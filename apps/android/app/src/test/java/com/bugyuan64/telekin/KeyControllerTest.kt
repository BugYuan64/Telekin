package com.bugyuan64.telekin

import android.view.KeyEvent
import com.bugyuan64.telekin.input.mapAndroidKeyCodeToWebCode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class KeyControllerTest {

    @Test
    fun mapsAllLettersAToZ() {
        val letterKeyCodes = intArrayOf(
            KeyEvent.KEYCODE_A, KeyEvent.KEYCODE_B, KeyEvent.KEYCODE_C, KeyEvent.KEYCODE_D,
            KeyEvent.KEYCODE_E, KeyEvent.KEYCODE_F, KeyEvent.KEYCODE_G, KeyEvent.KEYCODE_H,
            KeyEvent.KEYCODE_I, KeyEvent.KEYCODE_J, KeyEvent.KEYCODE_K, KeyEvent.KEYCODE_L,
            KeyEvent.KEYCODE_M, KeyEvent.KEYCODE_N, KeyEvent.KEYCODE_O, KeyEvent.KEYCODE_P,
            KeyEvent.KEYCODE_Q, KeyEvent.KEYCODE_R, KeyEvent.KEYCODE_S, KeyEvent.KEYCODE_T,
            KeyEvent.KEYCODE_U, KeyEvent.KEYCODE_V, KeyEvent.KEYCODE_W, KeyEvent.KEYCODE_X,
            KeyEvent.KEYCODE_Y, KeyEvent.KEYCODE_Z,
        )
        for (i in letterKeyCodes.indices) {
            val expected = "Key${('A'.code + i).toChar()}"
            assertEquals(expected, mapAndroidKeyCodeToWebCode(letterKeyCodes[i]))
        }
    }

    @Test
    fun mapsAllDigits0To9() {
        val digitKeyCodes = intArrayOf(
            KeyEvent.KEYCODE_0, KeyEvent.KEYCODE_1, KeyEvent.KEYCODE_2, KeyEvent.KEYCODE_3,
            KeyEvent.KEYCODE_4, KeyEvent.KEYCODE_5, KeyEvent.KEYCODE_6, KeyEvent.KEYCODE_7,
            KeyEvent.KEYCODE_8, KeyEvent.KEYCODE_9,
        )
        for (i in digitKeyCodes.indices) {
            assertEquals("Digit$i", mapAndroidKeyCodeToWebCode(digitKeyCodes[i]))
        }
    }

    @Test
    fun mapsModifiersLeftAndRight() {
        assertEquals("ShiftLeft", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_SHIFT_LEFT))
        assertEquals("ShiftRight", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_SHIFT_RIGHT))
        assertEquals("ControlLeft", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_CTRL_LEFT))
        assertEquals("ControlRight", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_CTRL_RIGHT))
        assertEquals("AltLeft", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_ALT_LEFT))
        assertEquals("AltRight", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_ALT_RIGHT))
        assertEquals("MetaLeft", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_META_LEFT))
        assertEquals("MetaRight", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_META_RIGHT))
    }

    @Test
    fun mapsArrowsNavigationAndEditingKeys() {
        assertEquals("ArrowUp", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_DPAD_UP))
        assertEquals("ArrowDown", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_DPAD_DOWN))
        assertEquals("ArrowLeft", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_DPAD_LEFT))
        assertEquals("ArrowRight", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_DPAD_RIGHT))

        assertEquals("Enter", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_ENTER))
        assertEquals("Escape", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_ESCAPE))
        assertEquals("Backspace", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_DEL))
        assertEquals("Delete", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_FORWARD_DEL))
        assertEquals("Tab", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_TAB))
        assertEquals("Space", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_SPACE))
        assertEquals("Insert", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_INSERT))
        assertEquals("Home", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_MOVE_HOME))
        assertEquals("End", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_MOVE_END))
        assertEquals("PageUp", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_PAGE_UP))
        assertEquals("PageDown", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_PAGE_DOWN))
    }

    @Test
    fun mapsFunctionKeysF1ToF12() {
        val fKeys = intArrayOf(
            KeyEvent.KEYCODE_F1, KeyEvent.KEYCODE_F2, KeyEvent.KEYCODE_F3, KeyEvent.KEYCODE_F4,
            KeyEvent.KEYCODE_F5, KeyEvent.KEYCODE_F6, KeyEvent.KEYCODE_F7, KeyEvent.KEYCODE_F8,
            KeyEvent.KEYCODE_F9, KeyEvent.KEYCODE_F10, KeyEvent.KEYCODE_F11, KeyEvent.KEYCODE_F12,
        )
        for (i in fKeys.indices) {
            assertEquals("F${i + 1}", mapAndroidKeyCodeToWebCode(fKeys[i]))
        }
    }

    @Test
    fun mapsPunctuationAndNumpad() {
        assertEquals("Minus", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_MINUS))
        assertEquals("Equal", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_EQUALS))
        assertEquals("BracketLeft", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_LEFT_BRACKET))
        assertEquals("BracketRight", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_RIGHT_BRACKET))
        assertEquals("Semicolon", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_SEMICOLON))
        assertEquals("Quote", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_APOSTROPHE))
        assertEquals("NumpadEnter", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_NUMPAD_ENTER))
        assertEquals("NumpadDecimal", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_NUMPAD_DOT))
        assertEquals("Numpad0", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_NUMPAD_0))
        assertEquals("Numpad9", mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_NUMPAD_9))
    }

    @Test
    fun returnsNullForUnknownOrSystemKeys() {
        assertNull(mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_UNKNOWN))
        assertNull(mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_VOLUME_UP))
        assertNull(mapAndroidKeyCodeToWebCode(KeyEvent.KEYCODE_POWER))
        assertNull(mapAndroidKeyCodeToWebCode(-999))
    }
}
