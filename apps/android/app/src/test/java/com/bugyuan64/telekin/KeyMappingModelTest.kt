package com.bugyuan64.telekin

import com.bugyuan64.telekin.data.KeymapItem
import com.bugyuan64.telekin.input.KeyMappingButtonAction
import com.bugyuan64.telekin.input.KeyMappingControl
import com.bugyuan64.telekin.input.KeyMappingModel
import com.bugyuan64.telekin.input.KeyMappingMouseButton
import com.bugyuan64.telekin.input.KeyMappingProfile
import com.bugyuan64.telekin.input.KeyMappingWheelSlot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

class KeyMappingModelTest {

    @Test
    fun builtinProfilesAreNonEmptyWellFormedAndHaveUniqueIds() {
        val profiles = KeyMappingModel.createDefaultProfiles()
        assertEquals(3, profiles.size)
        assertEquals(
            listOf("preset-fps-action", "preset-moba-rpg", "preset-productivity"),
            profiles.map { it.id },
        )

        for (profile in profiles) {
            assertTrue(profile.builtin)
            assertTrue(profile.name.isNotBlank())
            assertTrue(profile.controls.isNotEmpty())
            assertEquals(profile.controls.size, profile.controls.map { it.id }.toSet().size)
            assertEquals(profile, KeyMappingModel.sanitizeProfile(profile))
        }

        assertTrue(KeyMappingModel.COMMON_BINDABLE_KEYS.isNotEmpty())
        assertTrue(KeyMappingModel.COMMON_BINDABLE_KEYS.all { it.first.isNotBlank() && it.second.isNotBlank() })
    }

    @Test
    fun computeJoystickActiveKeysHandlesDeadzoneAndAllEightDirectionsDeterministically() {
        fun keys(dx: Float, dy: Float, radius: Float = 100f, deadzone: Float = 0.2f): List<String> =
            KeyMappingModel.computeJoystickActiveKeys(
                dx = dx,
                dy = dy,
                radius = radius,
                deadzone = deadzone,
                upCode = "KeyW",
                downCode = "KeyS",
                leftCode = "KeyA",
                rightCode = "KeyD",
            )

        // Inside deadzone and non-finite inputs
        assertEquals(emptyList<String>(), keys(0f, 0f))
        assertEquals(emptyList<String>(), keys(10f, 10f)) // hypot ~ 14.14 < 20
        assertEquals(emptyList<String>(), keys(Float.NaN, 50f))
        assertEquals(emptyList<String>(), keys(50f, Float.POSITIVE_INFINITY))

        // Deadzone clamps to [0.05, 0.60]
        assertEquals(emptyList<String>(), keys(4f, 0f, radius = 100f, deadzone = 0.0f))
        assertEquals(listOf("KeyD"), keys(6f, 0f, radius = 100f, deadzone = 0.0f))
        assertEquals(listOf("KeyD"), keys(65f, 0f, radius = 100f, deadzone = 0.99f))

        // All 8 directions in deterministic order: up -> down -> left -> right
        assertEquals(listOf("KeyW"), keys(0f, -80f)) // Up
        assertEquals(listOf("KeyW", "KeyD"), keys(80f, -80f)) // Up-Right
        assertEquals(listOf("KeyD"), keys(80f, 0f)) // Right
        assertEquals(listOf("KeyS", "KeyD"), keys(80f, 80f)) // Down-Right
        assertEquals(listOf("KeyS"), keys(0f, 80f)) // Down
        assertEquals(listOf("KeyS", "KeyA"), keys(-80f, 80f)) // Down-Left
        assertEquals(listOf("KeyA"), keys(-80f, 0f)) // Left
        assertEquals(listOf("KeyW", "KeyA"), keys(-80f, -80f)) // Up-Left
    }

    @Test
    fun computeWheelSectorIndexHandlesCancelRadiusAndClockwiseSlots() {
        // Cancel radius and invalid inputs
        assertEquals(-1, KeyMappingModel.computeWheelSectorIndex(0f, 0f, 4, 24f))
        assertEquals(-1, KeyMappingModel.computeWheelSectorIndex(10f, 10f, 4, 24f))
        assertEquals(-1, KeyMappingModel.computeWheelSectorIndex(40f, 0f, 0, 24f))
        assertEquals(-1, KeyMappingModel.computeWheelSectorIndex(Float.NaN, 40f, 4, 24f))

        // 4-slot wheel: slot 0 top, clockwise
        assertEquals(0, KeyMappingModel.computeWheelSectorIndex(0f, -40f, 4, 24f))
        assertEquals(1, KeyMappingModel.computeWheelSectorIndex(40f, 0f, 4, 24f))
        assertEquals(2, KeyMappingModel.computeWheelSectorIndex(0f, 40f, 4, 24f))
        assertEquals(3, KeyMappingModel.computeWheelSectorIndex(-40f, 0f, 4, 24f))

        // 6-slot wheel: centers at 0, 60, 120, 180, 240, 300 degrees clockwise from top (-PI/2)
        for (slot in 0 until 6) {
            val angle = -PI / 2.0 + slot * (2.0 * PI / 6.0)
            val dx = (cos(angle) * 60.0).toFloat()
            val dy = (sin(angle) * 60.0).toFloat()
            assertEquals("Expected slot $slot", slot, KeyMappingModel.computeWheelSectorIndex(dx, dy, 6, 24f))
        }
    }

    @Test
    fun sanitizeProfileClampsBoundsAndRejectsMalformedStructures() {
        val raw = KeyMappingProfile(
            id = "custom-clamp",
            name = "Clamp Profile",
            builtin = false,
            opacity = 5f,
            controls = listOf(
                KeyMappingControl.Button(
                    id = "dup-id",
                    label = "Jump",
                    xFrac = -1f,
                    yFrac = 2f,
                    sizeDp = 999f,
                    action = KeyMappingButtonAction.Key(code = "Space", hold = true),
                ),
                KeyMappingControl.Joystick(
                    id = "dup-id",
                    label = "Move",
                    xFrac = 0.01f,
                    yFrac = 0.99f,
                    sizeDp = 12f,
                    upCode = "KeyW",
                    downCode = "KeyS",
                    leftCode = "KeyA",
                    rightCode = "KeyD",
                    deadzone = 0.95f,
                ),
            ),
        )

        val sanitized = KeyMappingModel.sanitizeProfile(raw)
        assertNotNull(sanitized)
        sanitized!!
        assertEquals(KeyMappingModel.MAX_OPACITY, sanitized.opacity, 0.0001f)
        assertEquals(2, sanitized.controls.size)
        assertEquals("dup-id", sanitized.controls[0].id)
        assertEquals("dup-id-2", sanitized.controls[1].id)
        assertEquals(KeyMappingModel.MIN_COORD, sanitized.controls[0].xFrac, 0.0001f)
        assertEquals(KeyMappingModel.MAX_COORD, sanitized.controls[0].yFrac, 0.0001f)
        assertEquals(KeyMappingModel.MAX_SIZE_DP, sanitized.controls[0].sizeDp, 0.0001f)
        assertEquals(KeyMappingModel.MIN_SIZE_DP, sanitized.controls[1].sizeDp, 0.0001f)
        assertEquals(
            KeyMappingModel.MAX_DEADZONE,
            (sanitized.controls[1] as KeyMappingControl.Joystick).deadzone,
            0.0001f,
        )

        // Wheel with < 2 slots is rejected
        val invalidWheel = KeyMappingProfile(
            id = "bad-wheel",
            name = "Bad Wheel",
            controls = listOf(
                KeyMappingControl.Wheel(
                    id = "w1",
                    label = "W",
                    xFrac = 0.5f,
                    yFrac = 0.5f,
                    sizeDp = 70f,
                    slots = listOf(KeyMappingWheelSlot("s1", "1", listOf("Digit1"))),
                ),
            ),
        )
        assertNull(KeyMappingModel.sanitizeProfile(invalidWheel))
    }

    @Test
    fun pureJsonRoundtripsProfilesAndValidatesImportExport() {
        val customProfile = KeyMappingProfile(
            id = "custom-all-types",
            name = "全控件方案",
            builtin = false,
            opacity = 0.8f,
            controls = listOf(
                KeyMappingControl.Button(
                    id = "b-key",
                    label = "跳",
                    xFrac = 0.2f,
                    yFrac = 0.8f,
                    sizeDp = 56f,
                    action = KeyMappingButtonAction.Key(code = "Space", hold = true),
                ),
                KeyMappingControl.Button(
                    id = "b-sc",
                    label = "保存",
                    xFrac = 0.3f,
                    yFrac = 0.8f,
                    sizeDp = 52f,
                    action = KeyMappingButtonAction.Shortcut(codes = listOf("ControlLeft", "KeyS")),
                ),
                KeyMappingControl.Button(
                    id = "b-mouse",
                    label = "右键",
                    xFrac = 0.4f,
                    yFrac = 0.8f,
                    sizeDp = 52f,
                    action = KeyMappingButtonAction.Mouse(button = KeyMappingMouseButton.RIGHT, hold = false),
                ),
                KeyMappingControl.Button(
                    id = "b-macro",
                    label = "连招",
                    xFrac = 0.5f,
                    yFrac = 0.8f,
                    sizeDp = 52f,
                    action = KeyMappingButtonAction.Macro(macroId = "builtin-macro-copy-all"),
                ),
                KeyMappingControl.Joystick(
                    id = "j-wasd",
                    label = "WASD",
                    xFrac = 0.16f,
                    yFrac = 0.7f,
                    sizeDp = 124f,
                    upCode = "KeyW",
                    downCode = "KeyS",
                    leftCode = "KeyA",
                    rightCode = "KeyD",
                    deadzone = 0.25f,
                ),
                KeyMappingControl.Wheel(
                    id = "w-skills",
                    label = "技能",
                    xFrac = 0.78f,
                    yFrac = 0.6f,
                    sizeDp = 70f,
                    slots = listOf(
                        KeyMappingWheelSlot("s1", "Q", listOf("KeyQ")),
                        KeyMappingWheelSlot("s2", "E", listOf("KeyE")),
                        KeyMappingWheelSlot("s3", "R", listOf("ControlLeft", "KeyR")),
                    ),
                ),
            ),
        )

        val allProfiles = KeyMappingModel.createDefaultProfiles() + customProfile
        val encoded = KeyMappingModel.encodeProfilesJson(allProfiles)
        val decoded = KeyMappingModel.decodeProfilesJson(encoded)
        assertNotNull(decoded)
        assertEquals(allProfiles, decoded)

        // Export envelope and import back
        val exported = KeyMappingModel.exportProfileJson(customProfile)
        assertTrue(exported.contains("\"schemaVersion\": 1"))
        val imported = KeyMappingModel.importProfileJson(exported)
        assertTrue(imported.isSuccess)
        assertEquals(customProfile, imported.getOrThrow())

        // Bare profile JSON (Web format with x/y/size) is also accepted
        val bareWebJson = """
            {
              "id": "web-bare",
              "name": "Web 方案",
              "opacity": 0.65,
              "controls": [
                {
                  "kind": "button",
                  "id": "btn-1",
                  "label": "开火",
                  "x": 0.8,
                  "y": 0.7,
                  "size": 60,
                  "action": { "type": "mouse", "button": "left", "hold": true }
                }
              ]
            }
        """.trimIndent()
        val bareImported = KeyMappingModel.importProfileJson(bareWebJson)
        assertTrue(bareImported.isSuccess)
        assertEquals("web-bare", bareImported.getOrThrow().id)
        assertEquals(1, bareImported.getOrThrow().controls.size)

        // Error cases
        assertTrue(KeyMappingModel.importProfileJson("").isFailure)
        assertTrue(KeyMappingModel.importProfileJson("{invalid json").isFailure)
        assertTrue(
            KeyMappingModel.importProfileJson("""{"schemaVersion": 2, "profile": $bareWebJson}""").isFailure,
        )
        assertTrue(
            KeyMappingModel.importProfileJson("""{"id": "empty", "name": "Empty", "controls": []}""").isFailure,
        )
    }

    @Test
    fun migrateLegacyKeymapItemsCreatesValidCustomProfile() {
        val legacy = listOf(
            KeymapItem(id = "k1", label = "W", keyCode = "KeyW", xFrac = 0.01f, yFrac = 0.99f, sizeDp = 30f),
            KeymapItem(id = "k2", label = "Space", keyCode = "Space", xFrac = 0.82f, yFrac = 0.76f, sizeDp = 62f),
        )
        val migrated = KeyMappingModel.migrateLegacyKeymapItems(legacy)
        assertEquals("migrated-legacy-keymap", migrated.id)
        assertEquals(2, migrated.controls.size)
        val first = migrated.controls[0] as KeyMappingControl.Button
        assertEquals(KeyMappingModel.MIN_COORD, first.xFrac, 0.0001f)
        assertEquals(KeyMappingModel.MAX_COORD, first.yFrac, 0.0001f)
        assertEquals(KeyMappingModel.MIN_SIZE_DP, first.sizeDp, 0.0001f)
        assertEquals(KeyMappingButtonAction.Key(code = "KeyW", hold = true), first.action)
        assertEquals(migrated, KeyMappingModel.sanitizeProfile(migrated))
    }
}
