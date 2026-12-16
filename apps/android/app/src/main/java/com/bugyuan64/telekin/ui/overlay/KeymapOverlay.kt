package com.bugyuan64.telekin.ui.overlay

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Code
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.RestartAlt
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.bugyuan64.telekin.input.KeyMappingButtonAction
import com.bugyuan64.telekin.input.KeyMappingControl
import com.bugyuan64.telekin.input.KeyMappingModel
import com.bugyuan64.telekin.input.KeyMappingMouseButton
import com.bugyuan64.telekin.input.KeyMappingProfile
import com.bugyuan64.telekin.input.KeyMappingWheelSlot
import com.bugyuan64.telekin.input.MacroEngine
import com.bugyuan64.telekin.input.NamedRemoteShortcut
import com.bugyuan64.telekin.input.NamedShortcutKind
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import kotlinx.coroutines.CancellationException
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.math.sin

private val KEYMAP_IDLE_BG = Color(0xA60F172A)
private val KEYMAP_EDIT_BG = Color(0xCC1E293B)
private val KEYMAP_BORDER = Color(0x66FFFFFF)
private val KEYMAP_BAR_BG = Color(0xCC0F172A)

/**
 * Reference-counted tracker preventing stuck keys or mouse buttons when multiple virtual
 * controls share the same key, when toggling edit mode, switching profiles, or disposing.
 */
private class HeldInputTracker(
    private val getOnKeyEvent: () -> (String, Boolean) -> Unit,
    private val getOnMouseButton: () -> (KeyMappingMouseButton, Boolean) -> Unit,
) {
    private val heldKeys: MutableMap<String, MutableSet<String>> = LinkedHashMap()
    private val heldMouse: MutableMap<KeyMappingMouseButton, MutableSet<String>> = LinkedHashMap()

    fun pressKey(sourceId: String, code: String) {
        val normalized = code.trim()
        if (normalized.isEmpty()) return
        val sources = heldKeys.getOrPut(normalized) { LinkedHashSet() }
        val wasEmpty = sources.isEmpty()
        sources.add(sourceId)
        if (wasEmpty) {
            getOnKeyEvent()(normalized, true)
        }
    }

    fun releaseKey(sourceId: String, code: String) {
        val normalized = code.trim()
        if (normalized.isEmpty()) return
        val sources = heldKeys[normalized] ?: return
        if (sources.remove(sourceId) && sources.isEmpty()) {
            heldKeys.remove(normalized)
            getOnKeyEvent()(normalized, false)
        }
    }

    fun syncSourceKeys(sourceId: String, nextKeys: List<String>) {
        val cleaned = nextKeys.asSequence().map { it.trim() }.filter { it.isNotEmpty() }.toList()
        val nextSet = cleaned.toSet()
        val prevForSource = heldKeys.entries
            .filter { sourceId in it.value }
            .map { it.key }
            .toSet()

        for (oldKey in prevForSource) {
            if (oldKey !in nextSet) {
                releaseKey(sourceId, oldKey)
            }
        }
        for (newKey in cleaned) {
            if (newKey !in prevForSource) {
                pressKey(sourceId, newKey)
            }
        }
    }

    fun pressMouse(sourceId: String, button: KeyMappingMouseButton) {
        val sources = heldMouse.getOrPut(button) { LinkedHashSet() }
        val wasEmpty = sources.isEmpty()
        sources.add(sourceId)
        if (wasEmpty) {
            getOnMouseButton()(button, true)
        }
    }

    fun releaseMouse(sourceId: String, button: KeyMappingMouseButton) {
        val sources = heldMouse[button] ?: return
        if (sources.remove(sourceId) && sources.isEmpty()) {
            heldMouse.remove(button)
            getOnMouseButton()(button, false)
        }
    }

    fun releaseAllForSource(sourceId: String) {
        val keysToRelease = heldKeys.entries
            .filter { sourceId in it.value }
            .map { it.key }
        for (key in keysToRelease) {
            releaseKey(sourceId, key)
        }
        val mouseToRelease = heldMouse.entries
            .filter { sourceId in it.value }
            .map { it.key }
        for (btn in mouseToRelease) {
            releaseMouse(sourceId, btn)
        }
    }

    fun releaseAll() {
        val keys = heldKeys.keys.toList()
        heldKeys.clear()
        val keyCb = getOnKeyEvent()
        for (code in keys) {
            keyCb(code, false)
        }

        val buttons = heldMouse.keys.toList()
        heldMouse.clear()
        val mouseCb = getOnMouseButton()
        for (btn in buttons) {
            mouseCb(btn, false)
        }
    }
}

private data class ActiveWheelOverlayState(
    val control: KeyMappingControl.Wheel,
    val centerX: Float,
    val centerY: Float,
    val activeSectorIndex: Int,
    val cancelRadiusPx: Float,
    val outerRadiusPx: Float,
)

/**
 * Full-parity translucent virtual key-mapping overlay supporting:
 * - Multi-profile switching and persistence;
 * - Virtual Buttons (Key hold/tap, Shortcut, Mouse hold/click, Macro trigger);
 * - Virtual 8-Way Joysticks with deadzone and reference-counted direction keys;
 * - Radial Skill Wheels with translucent pie fan and center cancel ring;
 * - Visual edit mode with drag-to-reposition, tap-to-edit property dialog,
 *   add/delete controls, opacity slider, JSON import/export, and restore defaults.
 */
@Composable
fun KeymapOverlay(
    profiles: List<KeyMappingProfile>,
    activeProfileId: String,
    opacity: Float,
    namedShortcuts: List<NamedRemoteShortcut>,
    onKeyEvent: (webCode: String, pressed: Boolean) -> Unit,
    onShortcut: (codes: List<String>) -> Unit,
    onMouseButton: (button: KeyMappingMouseButton, pressed: Boolean) -> Unit,
    onRunMacro: (macroId: String) -> Unit,
    onUpdateProfile: (KeyMappingProfile) -> Unit,
    onSelectProfile: (profileId: String) -> Unit,
    onOpacityChange: (Float) -> Unit,
    onRestoreDefaults: () -> Unit,
    onImportProfile: (rawJson: String) -> Result<KeyMappingProfile>,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val density = LocalDensity.current

    val safeProfiles = remember(profiles) {
        profiles.ifEmpty { KeyMappingModel.createDefaultProfiles() }
    }
    val activeProfile = remember(safeProfiles, activeProfileId) {
        safeProfiles.firstOrNull { it.id == activeProfileId } ?: safeProfiles.first()
    }

    var containerSize by remember { mutableStateOf(IntSize.Zero) }
    var editMode by rememberSaveable { mutableStateOf(false) }
    var draftProfile by remember { mutableStateOf(activeProfile) }
    var editingControlId by remember { mutableStateOf<String?>(null) }
    var showJsonDialog by remember { mutableStateOf(false) }
    var showRestoreDialog by remember { mutableStateOf(false) }
    var activeWheelState by remember { mutableStateOf<ActiveWheelOverlayState?>(null) }

    LaunchedEffect(activeProfile) {
        draftProfile = activeProfile
    }

    val latestOnKeyEvent by rememberUpdatedState(onKeyEvent)
    val latestOnShortcut by rememberUpdatedState(onShortcut)
    val latestOnMouseButton by rememberUpdatedState(onMouseButton)
    val latestOnRunMacro by rememberUpdatedState(onRunMacro)
    val latestOnUpdateProfile by rememberUpdatedState(onUpdateProfile)

    val inputTracker = remember {
        HeldInputTracker(
            getOnKeyEvent = { latestOnKeyEvent },
            getOnMouseButton = { latestOnMouseButton },
        )
    }

    // Release all held inputs whenever edit mode activates, active profile switches, or overlay disposes.
    LaunchedEffect(editMode) {
        if (editMode) {
            activeWheelState = null
            inputTracker.releaseAll()
        } else {
            editingControlId = null
        }
    }

    LaunchedEffect(activeProfile.id) {
        activeWheelState = null
        editingControlId = null
        inputTracker.releaseAll()
    }

    DisposableEffect(Unit) {
        onDispose {
            activeWheelState = null
            inputTracker.releaseAll()
        }
    }

    val clampedOpacity = opacity.coerceIn(KeyMappingModel.MIN_OPACITY, KeyMappingModel.MAX_OPACITY)
    val renderAlpha = if (editMode) maxOf(clampedOpacity, 0.85f) else clampedOpacity

    fun commitProfile(updated: KeyMappingProfile) {
        draftProfile = updated
        latestOnUpdateProfile(updated)
    }

    fun addControl(newControl: KeyMappingControl) {
        if (draftProfile.controls.size >= KeyMappingModel.MAX_CONTROLS_PER_PROFILE) return
        val updated = draftProfile.copy(controls = draftProfile.controls + newControl)
        commitProfile(updated)
        editingControlId = newControl.id
    }

    fun nextSpawnPosition(): Pair<Float, Float> {
        val idx = draftProfile.controls.size
        val x = (0.50f + ((idx % 5) - 2) * 0.045f).coerceIn(KeyMappingModel.MIN_COORD, KeyMappingModel.MAX_COORD)
        val y = (0.52f + (((idx / 5) % 3) - 1) * 0.06f).coerceIn(KeyMappingModel.MIN_COORD, KeyMappingModel.MAX_COORD)
        return x to y
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .onSizeChanged { containerSize = it },
    ) {
        // Controls layer
        if (containerSize.width > 0 && containerSize.height > 0) {
            draftProfile.controls.forEach { control ->
                val sizePx = with(density) { control.sizeDp.dp.toPx() }
                val centerX = (control.xFrac * containerSize.width).roundToInt()
                val centerY = (control.yFrac * containerSize.height).roundToInt()
                val offsetX = (centerX - sizePx / 2f).roundToInt()
                val offsetY = (centerY - sizePx / 2f).roundToInt()

                val dragDeltaHandler: (Float, Float) -> Unit = { dxFrac, dyFrac ->
                    draftProfile = draftProfile.copy(
                        controls = draftProfile.controls.map { existing ->
                            if (existing.id == control.id) {
                                moveControlClamped(existing, dxFrac, dyFrac)
                            } else {
                                existing
                            }
                        },
                    )
                }
                val dragEndHandler: () -> Unit = {
                    latestOnUpdateProfile(draftProfile)
                }
                val tapEditHandler: () -> Unit = {
                    editingControlId = control.id
                }

                when (control) {
                    is KeyMappingControl.Button -> {
                        VirtualKeymapButton(
                            control = control,
                            editMode = editMode,
                            renderAlpha = renderAlpha,
                            containerSize = containerSize,
                            namedShortcuts = namedShortcuts,
                            inputTracker = inputTracker,
                            onKeyEvent = latestOnKeyEvent,
                            onShortcut = latestOnShortcut,
                            onMouseButton = latestOnMouseButton,
                            onRunMacro = latestOnRunMacro,
                            onDragDelta = dragDeltaHandler,
                            onDragEnd = dragEndHandler,
                            onTapEdit = tapEditHandler,
                            modifier = Modifier.offset { IntOffset(offsetX, offsetY) },
                        )
                    }

                    is KeyMappingControl.Joystick -> {
                        VirtualJoystickControl(
                            control = control,
                            editMode = editMode,
                            renderAlpha = renderAlpha,
                            containerSize = containerSize,
                            inputTracker = inputTracker,
                            onDragDelta = dragDeltaHandler,
                            onDragEnd = dragEndHandler,
                            onTapEdit = tapEditHandler,
                            modifier = Modifier.offset { IntOffset(offsetX, offsetY) },
                        )
                    }

                    is KeyMappingControl.Wheel -> {
                        VirtualWheelTriggerControl(
                            control = control,
                            editMode = editMode,
                            renderAlpha = renderAlpha,
                            containerSize = containerSize,
                            overlayCenterX = centerX.toFloat(),
                            overlayCenterY = centerY.toFloat(),
                            isExpanded = activeWheelState?.control?.id == control.id,
                            onKeyEvent = latestOnKeyEvent,
                            onShortcut = latestOnShortcut,
                            onWheelExpanded = { overlayState -> activeWheelState = overlayState },
                            onWheelClosed = {
                                if (activeWheelState?.control?.id == control.id) {
                                    activeWheelState = null
                                }
                            },
                            onDragDelta = dragDeltaHandler,
                            onDragEnd = dragEndHandler,
                            onTapEdit = tapEditHandler,
                            modifier = Modifier.offset { IntOffset(offsetX, offsetY) },
                        )
                    }
                }
            }
        }

        // Expanded radial skill wheel fan drawn unclipped above all controls
        activeWheelState?.let { wheelOverlay ->
            RadialWheelFanOverlay(
                state = wheelOverlay,
                modifier = Modifier.fillMaxSize(),
            )
        }

        // Top translucent profile switcher + Edit/Lock bar & expandable edit toolbar
        Column(
            modifier = Modifier
                .align(Alignment.TopStart)
                .statusBarsPadding()
                .padding(start = 12.dp, top = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = KEYMAP_BAR_BG,
                border = BorderStroke(1.dp, Color(0x44FFFFFF)),
            ) {
                Row(
                    modifier = Modifier
                        .padding(horizontal = 8.dp, vertical = 4.dp)
                        .widthIn(max = 360.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .weight(1f, fill = false)
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        safeProfiles.forEach { profile ->
                            val selected = profile.id == activeProfile.id
                            Surface(
                                modifier = Modifier.clickable { onSelectProfile(profile.id) },
                                shape = RoundedCornerShape(999.dp),
                                color = if (selected) {
                                    tokens.accentPrimary.copy(alpha = 0.28f)
                                } else {
                                    Color(0x22FFFFFF)
                                },
                                border = BorderStroke(
                                    width = 1.dp,
                                    color = if (selected) tokens.accentPrimary else Color.Transparent,
                                ),
                            ) {
                                Text(
                                    text = profile.name,
                                    style = MaterialTheme.typography.labelSmall,
                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                    color = if (selected) tokens.accentPrimary else Color.White,
                                    maxLines = 1,
                                    modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp),
                                )
                            }
                        }
                    }

                    Surface(
                        modifier = Modifier.clickable { editMode = !editMode },
                        shape = RoundedCornerShape(999.dp),
                        color = if (editMode) tokens.statusWarn.copy(alpha = 0.25f) else Color(0x26FFFFFF),
                        border = BorderStroke(
                            1.dp,
                            if (editMode) tokens.statusWarn else Color.Transparent,
                        ),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = if (editMode) Icons.Rounded.Edit else Icons.Rounded.Lock,
                                contentDescription = null,
                                tint = if (editMode) tokens.statusWarn else Color.White,
                                modifier = Modifier.size(13.dp),
                            )
                            Spacer(modifier = Modifier.width(4.dp))
                            Text(
                                text = if (editMode) "编辑中" else "已锁定",
                                style = MaterialTheme.typography.labelSmall,
                                color = if (editMode) tokens.statusWarn else Color.White,
                            )
                        }
                    }
                }
            }

            if (editMode) {
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = Color(0xE00F172A),
                    border = BorderStroke(1.dp, tokens.statusWarn.copy(alpha = 0.55f)),
                    modifier = Modifier.widthIn(max = 360.dp),
                ) {
                    Column(
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        val canAdd = draftProfile.controls.size < KeyMappingModel.MAX_CONTROLS_PER_PROFILE
                        Row(
                            modifier = Modifier.horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            EditToolPill(
                                label = "+ 按键",
                                enabled = canAdd,
                                accentColor = tokens.accentPrimary,
                                onClick = {
                                    val (x, y) = nextSpawnPosition()
                                    addControl(
                                        KeyMappingControl.Button(
                                            id = "btn-${System.currentTimeMillis()}",
                                            label = "按键",
                                            xFrac = x,
                                            yFrac = y,
                                            sizeDp = 54f,
                                            action = KeyMappingButtonAction.Key(code = "Space", hold = true),
                                        ),
                                    )
                                },
                            )
                            EditToolPill(
                                label = "+ 摇杆",
                                enabled = canAdd,
                                accentColor = tokens.accentPrimary,
                                onClick = {
                                    val (x, y) = nextSpawnPosition()
                                    addControl(
                                        KeyMappingControl.Joystick(
                                            id = "joy-${System.currentTimeMillis()}",
                                            label = "WASD",
                                            xFrac = x,
                                            yFrac = y,
                                            sizeDp = 124f,
                                            upCode = "KeyW",
                                            downCode = "KeyS",
                                            leftCode = "KeyA",
                                            rightCode = "KeyD",
                                            deadzone = KeyMappingModel.DEFAULT_DEADZONE,
                                        ),
                                    )
                                },
                            )
                            EditToolPill(
                                label = "+ 轮盘",
                                enabled = canAdd,
                                accentColor = tokens.accentPrimary,
                                onClick = {
                                    val (x, y) = nextSpawnPosition()
                                    addControl(
                                        KeyMappingControl.Wheel(
                                            id = "wheel-${System.currentTimeMillis()}",
                                            label = "技能",
                                            xFrac = x,
                                            yFrac = y,
                                            sizeDp = 68f,
                                            slots = listOf(
                                                KeyMappingWheelSlot("slot-1", "1", listOf("Digit1")),
                                                KeyMappingWheelSlot("slot-2", "2", listOf("Digit2")),
                                                KeyMappingWheelSlot("slot-3", "3", listOf("Digit3")),
                                                KeyMappingWheelSlot("slot-4", "4", listOf("Digit4")),
                                            ),
                                        ),
                                    )
                                },
                            )
                            EditToolPill(
                                label = "JSON 导入/导出",
                                icon = Icons.Rounded.Code,
                                accentColor = Color.White,
                                onClick = { showJsonDialog = true },
                            )
                            EditToolPill(
                                label = "还原默认",
                                icon = Icons.Rounded.RestartAlt,
                                accentColor = tokens.statusWarn,
                                onClick = { showRestoreDialog = true },
                            )
                        }

                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = "透明度 ${(clampedOpacity * 100).roundToInt()}%",
                                style = MaterialTheme.typography.labelSmall,
                                color = Color(0xFFCBD5E1),
                            )
                            Slider(
                                value = clampedOpacity,
                                onValueChange = { onOpacityChange(it) },
                                valueRange = KeyMappingModel.MIN_OPACITY..KeyMappingModel.MAX_OPACITY,
                                modifier = Modifier
                                    .weight(1f)
                                    .height(24.dp),
                            )
                        }

                        Text(
                            text = "拖动控件调整位置，点击控件编辑绑定属性（${draftProfile.controls.size}/${KeyMappingModel.MAX_CONTROLS_PER_PROFILE}）",
                            style = MaterialTheme.typography.labelSmall,
                            color = Color(0xFF94A3B8),
                        )
                    }
                }
            }
        }
    }

    // Control Property Editor Dialog
    val editingControl = remember(editingControlId, draftProfile) {
        editingControlId?.let { id -> draftProfile.controls.firstOrNull { it.id == id } }
    }
    if (editingControl != null) {
        ControlPropertyEditorDialog(
            control = editingControl,
            namedShortcuts = namedShortcuts,
            onSave = { updatedControl ->
                val updatedProfile = draftProfile.copy(
                    controls = draftProfile.controls.map {
                        if (it.id == updatedControl.id) updatedControl else it
                    },
                )
                commitProfile(updatedProfile)
                editingControlId = null
            },
            onDelete = {
                inputTracker.releaseAllForSource(editingControl.id)
                val updatedProfile = draftProfile.copy(
                    controls = draftProfile.controls.filterNot { it.id == editingControl.id },
                )
                commitProfile(updatedProfile)
                editingControlId = null
            },
            onDismiss = { editingControlId = null },
        )
    }

    // JSON Import/Export Dialog
    if (showJsonDialog) {
        ProfileJsonImportExportDialog(
            activeProfile = draftProfile,
            onImportProfile = onImportProfile,
            onDismiss = { showJsonDialog = false },
        )
    }

    // Restore Defaults Confirmation Dialog
    if (showRestoreDialog) {
        AlertDialog(
            onDismissRequest = { showRestoreDialog = false },
            title = { Text("还原默认键位方案") },
            text = { Text("确定要将所有虚拟键位方案还原为内置默认配置吗？当前自定义修改将被重置。") },
            confirmButton = {
                Button(
                    onClick = {
                        showRestoreDialog = false
                        editingControlId = null
                        inputTracker.releaseAll()
                        onRestoreDefaults()
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = tokens.statusWarn),
                ) {
                    Text("还原默认")
                }
            },
            dismissButton = {
                TextButton(onClick = { showRestoreDialog = false }) {
                    Text("取消")
                }
            },
        )
    }
}

@Composable
private fun EditToolPill(
    label: String,
    accentColor: Color,
    enabled: Boolean = true,
    icon: androidx.compose.ui.graphics.vector.ImageVector? = null,
    onClick: () -> Unit,
) {
    Surface(
        modifier = Modifier
            .alpha(if (enabled) 1f else 0.45f)
            .clickable(enabled = enabled, onClick = onClick),
        shape = RoundedCornerShape(999.dp),
        color = Color(0x28FFFFFF),
        border = BorderStroke(1.dp, accentColor.copy(alpha = 0.55f)),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            if (icon != null) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier.size(13.dp),
                )
            }
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                color = accentColor,
                maxLines = 1,
            )
        }
    }
}

@Composable
private fun VirtualKeymapButton(
    control: KeyMappingControl.Button,
    editMode: Boolean,
    renderAlpha: Float,
    containerSize: IntSize,
    namedShortcuts: List<NamedRemoteShortcut>,
    inputTracker: HeldInputTracker,
    onKeyEvent: (String, Boolean) -> Unit,
    onShortcut: (List<String>) -> Unit,
    onMouseButton: (KeyMappingMouseButton, Boolean) -> Unit,
    onRunMacro: (String) -> Unit,
    onDragDelta: (Float, Float) -> Unit,
    onDragEnd: () -> Unit,
    onTapEdit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val latestControl by rememberUpdatedState(control)
    val latestOnKeyEvent by rememberUpdatedState(onKeyEvent)
    val latestOnShortcut by rememberUpdatedState(onShortcut)
    val latestOnMouseButton by rememberUpdatedState(onMouseButton)
    val latestOnRunMacro by rememberUpdatedState(onRunMacro)
    val latestDragDelta by rememberUpdatedState(onDragDelta)
    val latestDragEnd by rememberUpdatedState(onDragEnd)
    val latestTapEdit by rememberUpdatedState(onTapEdit)
    var pressed by remember { mutableStateOf(false) }

    DisposableEffect(control.id, editMode) {
        onDispose {
            pressed = false
            inputTracker.releaseAllForSource(control.id)
        }
    }

    val subBadge = remember(control.action, control.label, namedShortcuts) {
        when (val action = control.action) {
            is KeyMappingButtonAction.Key -> {
                val formatted = KeyMappingModel.formatKeyCodeLabel(action.code)
                if (formatted.equals(control.label, ignoreCase = true)) null else formatted
            }

            is KeyMappingButtonAction.Shortcut -> MacroEngine.formatKeyCodesSummary(action.codes)
            is KeyMappingButtonAction.Mouse -> formatMouseButtonShort(action.button)
            is KeyMappingButtonAction.Macro -> {
                if (namedShortcuts.any { it.id == action.macroId }) "宏" else "未绑定"
            }
        }
    }

    val gestureModifier = if (editMode) {
        Modifier.editControlGesture(
            key1 = control.id,
            containerSize = containerSize,
            onDragDelta = { dx, dy -> latestDragDelta(dx, dy) },
            onDragEnd = { latestDragEnd() },
            onTap = { latestTapEdit() },
        )
    } else {
        Modifier.pointerInput(control.id, control.action) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                down.consume()
                val pointerId = down.id
                pressed = true
                val act = latestControl.action
                when (act) {
                    is KeyMappingButtonAction.Key -> {
                        if (act.hold) {
                            inputTracker.pressKey(latestControl.id, act.code)
                        } else {
                            latestOnKeyEvent(act.code, true)
                            latestOnKeyEvent(act.code, false)
                        }
                    }

                    is KeyMappingButtonAction.Shortcut -> {
                        latestOnShortcut(act.codes)
                    }

                    is KeyMappingButtonAction.Mouse -> {
                        if (act.hold) {
                            inputTracker.pressMouse(latestControl.id, act.button)
                        } else {
                            latestOnMouseButton(act.button, true)
                            latestOnMouseButton(act.button, false)
                        }
                    }

                    is KeyMappingButtonAction.Macro -> {
                        latestOnRunMacro(act.macroId)
                    }
                }
                try {
                    while (true) {
                        val event = awaitPointerEvent()
                        val change = event.changes.firstOrNull { it.id == pointerId } ?: break
                        if (!change.pressed) {
                            change.consume()
                            break
                        }
                        change.consume()
                    }
                } finally {
                    pressed = false
                    when (act) {
                        is KeyMappingButtonAction.Key -> {
                            if (act.hold) {
                                inputTracker.releaseKey(latestControl.id, act.code)
                            }
                        }

                        is KeyMappingButtonAction.Mouse -> {
                            if (act.hold) {
                                inputTracker.releaseMouse(latestControl.id, act.button)
                            }
                        }

                        else -> Unit
                    }
                }
            }
        }
    }

    val isMacroAction = control.action is KeyMappingButtonAction.Macro
    Surface(
        modifier = modifier
            .size(control.sizeDp.dp)
            .alpha(renderAlpha)
            .then(gestureModifier),
        shape = CircleShape,
        color = when {
            editMode -> KEYMAP_EDIT_BG
            pressed -> tokens.accentPrimary.copy(alpha = 0.52f)
            isMacroAction -> Color(0xB31E1B4B)
            else -> KEYMAP_IDLE_BG
        },
        border = BorderStroke(
            width = if (pressed || editMode) 1.6.dp else 1.dp,
            color = when {
                editMode -> tokens.statusWarn
                pressed -> tokens.accentPrimary
                isMacroAction -> tokens.statusWarn.copy(alpha = 0.8f)
                else -> KEYMAP_BORDER
            },
        ),
        shadowElevation = 3.dp,
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Text(
                text = control.label,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.SemiBold,
                color = Color.White,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (!subBadge.isNullOrBlank() && control.sizeDp >= 48f) {
                Text(
                    text = subBadge,
                    fontSize = 9.sp,
                    lineHeight = 11.sp,
                    color = if (isMacroAction) tokens.statusWarn else Color(0xFF94A3B8),
                    textAlign = TextAlign.Center,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun VirtualJoystickControl(
    control: KeyMappingControl.Joystick,
    editMode: Boolean,
    renderAlpha: Float,
    containerSize: IntSize,
    inputTracker: HeldInputTracker,
    onDragDelta: (Float, Float) -> Unit,
    onDragEnd: () -> Unit,
    onTapEdit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val latestControl by rememberUpdatedState(control)
    val latestDragDelta by rememberUpdatedState(onDragDelta)
    val latestDragEnd by rememberUpdatedState(onDragEnd)
    val latestTapEdit by rememberUpdatedState(onTapEdit)

    var knobOffset by remember { mutableStateOf(Offset.Zero) }
    var activeKeys by remember { mutableStateOf<Set<String>>(emptySet()) }
    var isEngaged by remember { mutableStateOf(false) }

    DisposableEffect(control.id, editMode) {
        onDispose {
            knobOffset = Offset.Zero
            activeKeys = emptySet()
            isEngaged = false
            inputTracker.releaseAllForSource(control.id)
        }
    }

    val upLabel = remember(control.upCode) { KeyMappingModel.formatKeyCodeLabel(control.upCode) }
    val downLabel = remember(control.downCode) { KeyMappingModel.formatKeyCodeLabel(control.downCode) }
    val leftLabel = remember(control.leftCode) { KeyMappingModel.formatKeyCodeLabel(control.leftCode) }
    val rightLabel = remember(control.rightCode) { KeyMappingModel.formatKeyCodeLabel(control.rightCode) }

    val gestureModifier = if (editMode) {
        Modifier.editControlGesture(
            key1 = control.id,
            containerSize = containerSize,
            onDragDelta = { dx, dy -> latestDragDelta(dx, dy) },
            onDragEnd = { latestDragEnd() },
            onTap = { latestTapEdit() },
        )
    } else {
        Modifier.pointerInput(
            control.id,
            control.upCode,
            control.downCode,
            control.leftCode,
            control.rightCode,
            control.deadzone,
        ) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                down.consume()
                val pointerId = down.id
                val centerX = size.width / 2f
                val centerY = size.height / 2f
                val radiusPx = (minOf(size.width, size.height) / 2f).coerceAtLeast(1f)
                val maxTravelPx = radiusPx * 0.62f

                fun updateFromPosition(pos: Offset) {
                    val dx = pos.x - centerX
                    val dy = pos.y - centerY
                    val dist = hypot(dx, dy)
                    knobOffset = if (dist > maxTravelPx && dist > 0f) {
                        Offset(dx / dist * maxTravelPx, dy / dist * maxTravelPx)
                    } else {
                        Offset(dx, dy)
                    }
                    val nextKeys = KeyMappingModel.computeJoystickActiveKeys(
                        dx = dx,
                        dy = dy,
                        radius = radiusPx,
                        deadzone = latestControl.deadzone,
                        upCode = latestControl.upCode,
                        downCode = latestControl.downCode,
                        leftCode = latestControl.leftCode,
                        rightCode = latestControl.rightCode,
                    )
                    activeKeys = nextKeys.toSet()
                    inputTracker.syncSourceKeys(latestControl.id, nextKeys)
                }

                isEngaged = true
                updateFromPosition(down.position)
                try {
                    while (true) {
                        val event = awaitPointerEvent()
                        val change = event.changes.firstOrNull { it.id == pointerId } ?: break
                        if (!change.pressed) {
                            change.consume()
                            break
                        }
                        change.consume()
                        updateFromPosition(change.position)
                    }
                } finally {
                    isEngaged = false
                    knobOffset = Offset.Zero
                    activeKeys = emptySet()
                    inputTracker.releaseAllForSource(latestControl.id)
                }
            }
        }
    }

    val ringBorderColor = when {
        editMode -> tokens.statusWarn
        isEngaged -> tokens.accentPrimary
        else -> KEYMAP_BORDER
    }

    Box(
        modifier = modifier
            .size(control.sizeDp.dp)
            .alpha(renderAlpha)
            .then(gestureModifier),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val outerRadius = minOf(size.width, size.height) / 2f
            val center = Offset(size.width / 2f, size.height / 2f)

            // Outer translucent base disc
            drawCircle(
                color = if (editMode) KEYMAP_EDIT_BG else KEYMAP_IDLE_BG,
                radius = outerRadius,
                center = center,
                style = Fill,
            )
            // Deadzone ring
            drawCircle(
                color = Color(0x2EFFFFFF),
                radius = outerRadius * control.deadzone.coerceIn(
                    KeyMappingModel.MIN_DEADZONE,
                    KeyMappingModel.MAX_DEADZONE,
                ),
                center = center,
                style = Stroke(width = 1.dp.toPx()),
            )
            // Outer border
            drawCircle(
                color = ringBorderColor,
                radius = outerRadius - 1.dp.toPx(),
                center = center,
                style = Stroke(width = if (isEngaged || editMode) 1.8.dp.toPx() else 1.2.dp.toPx()),
            )

            // Movable thumb knob
            val knobRadius = (outerRadius * 0.36f).coerceIn(14.dp.toPx(), 28.dp.toPx())
            val knobCenter = Offset(center.x + knobOffset.x, center.y + knobOffset.y)
            drawCircle(
                color = if (isEngaged) {
                    tokens.accentPrimary.copy(alpha = 0.58f)
                } else {
                    Color(0x52FFFFFF)
                },
                radius = knobRadius,
                center = knobCenter,
                style = Fill,
            )
            drawCircle(
                color = if (isEngaged) tokens.accentPrimary else Color(0xAAFFFFFF),
                radius = knobRadius,
                center = knobCenter,
                style = Stroke(width = 1.5.dp.toPx()),
            )
        }

        // Direction labels around perimeter
        Text(
            text = upLabel,
            fontSize = 10.sp,
            fontWeight = FontWeight.SemiBold,
            color = if (control.upCode in activeKeys) tokens.accentPrimary else Color(0xBBFFFFFF),
            modifier = Modifier
                .align(Alignment.TopCenter)
                .padding(top = 6.dp),
        )
        Text(
            text = downLabel,
            fontSize = 10.sp,
            fontWeight = FontWeight.SemiBold,
            color = if (control.downCode in activeKeys) tokens.accentPrimary else Color(0xBBFFFFFF),
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .padding(bottom = 6.dp),
        )
        Text(
            text = leftLabel,
            fontSize = 10.sp,
            fontWeight = FontWeight.SemiBold,
            color = if (control.leftCode in activeKeys) tokens.accentPrimary else Color(0xBBFFFFFF),
            modifier = Modifier
                .align(Alignment.CenterStart)
                .padding(start = 7.dp),
        )
        Text(
            text = rightLabel,
            fontSize = 10.sp,
            fontWeight = FontWeight.SemiBold,
            color = if (control.rightCode in activeKeys) tokens.accentPrimary else Color(0xBBFFFFFF),
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 7.dp),
        )
    }
}

@Composable
private fun VirtualWheelTriggerControl(
    control: KeyMappingControl.Wheel,
    editMode: Boolean,
    renderAlpha: Float,
    containerSize: IntSize,
    overlayCenterX: Float,
    overlayCenterY: Float,
    isExpanded: Boolean,
    onKeyEvent: (String, Boolean) -> Unit,
    onShortcut: (List<String>) -> Unit,
    onWheelExpanded: (ActiveWheelOverlayState) -> Unit,
    onWheelClosed: () -> Unit,
    onDragDelta: (Float, Float) -> Unit,
    onDragEnd: () -> Unit,
    onTapEdit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val density = LocalDensity.current
    val latestControl by rememberUpdatedState(control)
    val latestOverlayCenterX by rememberUpdatedState(overlayCenterX)
    val latestOverlayCenterY by rememberUpdatedState(overlayCenterY)
    val latestOnKeyEvent by rememberUpdatedState(onKeyEvent)
    val latestOnShortcut by rememberUpdatedState(onShortcut)
    val latestOnWheelExpanded by rememberUpdatedState(onWheelExpanded)
    val latestOnWheelClosed by rememberUpdatedState(onWheelClosed)
    val latestDragDelta by rememberUpdatedState(onDragDelta)
    val latestDragEnd by rememberUpdatedState(onDragEnd)
    val latestTapEdit by rememberUpdatedState(onTapEdit)

    val cancelRadiusPx = with(density) { 26.dp.toPx() }.coerceAtLeast(KeyMappingModel.DEFAULT_WHEEL_CANCEL_RADIUS_PX)
    val outerRadiusPx = maxOf(
        with(density) { (control.sizeDp * 1.45f).dp.toPx() },
        with(density) { 104.dp.toPx() },
    )

    DisposableEffect(control.id, editMode) {
        onDispose {
            latestOnWheelClosed()
        }
    }

    val gestureModifier = if (editMode) {
        Modifier.editControlGesture(
            key1 = control.id,
            containerSize = containerSize,
            onDragDelta = { dx, dy -> latestDragDelta(dx, dy) },
            onDragEnd = { latestDragEnd() },
            onTap = { latestTapEdit() },
        )
    } else {
        Modifier.pointerInput(control.id, control.slots, cancelRadiusPx, outerRadiusPx) {
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                down.consume()
                val pointerId = down.id
                val localCenterX = size.width / 2f
                val localCenterY = size.height / 2f
                var selectedSector = -1
                var cancelled = false

                fun publishOverlay(sector: Int) {
                    latestOnWheelExpanded(
                        ActiveWheelOverlayState(
                            control = latestControl,
                            centerX = latestOverlayCenterX,
                            centerY = latestOverlayCenterY,
                            activeSectorIndex = sector,
                            cancelRadiusPx = cancelRadiusPx,
                            outerRadiusPx = outerRadiusPx,
                        ),
                    )
                }

                publishOverlay(-1)
                try {
                    while (true) {
                        val event = awaitPointerEvent()
                        val change = event.changes.firstOrNull { it.id == pointerId }
                        if (change == null) {
                            cancelled = true
                            break
                        }
                        if (change.isConsumed) {
                            cancelled = true
                            break
                        }
                        val dx = change.position.x - localCenterX
                        val dy = change.position.y - localCenterY
                        selectedSector = KeyMappingModel.computeWheelSectorIndex(
                            dx = dx,
                            dy = dy,
                            slotCount = latestControl.slots.size,
                            cancelRadiusPx = cancelRadiusPx,
                        )
                        publishOverlay(selectedSector)
                        if (!change.pressed) {
                            change.consume()
                            break
                        }
                        change.consume()
                    }
                } catch (e: CancellationException) {
                    cancelled = true
                    throw e
                } finally {
                    latestOnWheelClosed()
                }

                if (!cancelled && selectedSector in latestControl.slots.indices) {
                    val slot = latestControl.slots[selectedSector]
                    if (slot.codes.size == 1) {
                        val code = slot.codes[0]
                        latestOnKeyEvent(code, true)
                        latestOnKeyEvent(code, false)
                    } else if (slot.codes.isNotEmpty()) {
                        latestOnShortcut(slot.codes)
                    }
                }
            }
        }
    }

    Surface(
        modifier = modifier
            .size(control.sizeDp.dp)
            .alpha(renderAlpha)
            .then(gestureModifier),
        shape = CircleShape,
        color = when {
            editMode -> KEYMAP_EDIT_BG
            isExpanded -> tokens.accentPrimary.copy(alpha = 0.45f)
            else -> KEYMAP_IDLE_BG
        },
        border = BorderStroke(
            width = if (isExpanded || editMode) 1.8.dp else 1.2.dp,
            color = when {
                editMode -> tokens.statusWarn
                isExpanded -> tokens.accentPrimary
                else -> tokens.accentPrimary.copy(alpha = 0.65f)
            },
        ),
        shadowElevation = 3.dp,
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Text(
                text = control.label,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.SemiBold,
                color = Color.White,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = tokens.accentPrimary.copy(alpha = 0.24f),
            ) {
                Text(
                    text = "${control.slots.size}格",
                    fontSize = 9.sp,
                    lineHeight = 11.sp,
                    color = tokens.accentPrimary,
                    modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                )
            }
        }
    }
}

@Composable
private fun RadialWheelFanOverlay(
    state: ActiveWheelOverlayState,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val density = LocalDensity.current
    val slots = state.control.slots
    if (slots.isEmpty()) return

    val innerRadius = state.cancelRadiusPx
    val outerRadius = state.outerRadiusPx
    val labelRadius = (innerRadius + outerRadius) * 0.54f
    val sweepDeg = 360f / slots.size.toFloat()

    Box(modifier = modifier.fillMaxSize()) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val cx = state.centerX
            val cy = state.centerY
            val outerTopLeft = Offset(cx - outerRadius, cy - outerRadius)
            val outerSize = Size(outerRadius * 2f, outerRadius * 2f)

            // Draw each pie sector wedge
            slots.indices.forEach { index ->
                val startAngle = -90f - sweepDeg / 2f + index * sweepDeg
                val isSelected = index == state.activeSectorIndex
                drawArc(
                    color = if (isSelected) {
                        tokens.accentPrimary.copy(alpha = 0.56f)
                    } else {
                        Color(0xC40F172A)
                    },
                    startAngle = startAngle,
                    sweepAngle = sweepDeg,
                    useCenter = true,
                    topLeft = outerTopLeft,
                    size = outerSize,
                    style = Fill,
                )

                // Sector separator ray
                val boundaryRad = Math.toRadians(startAngle.toDouble())
                val startPt = Offset(
                    x = cx + (cos(boundaryRad) * innerRadius).toFloat(),
                    y = cy + (sin(boundaryRad) * innerRadius).toFloat(),
                )
                val endPt = Offset(
                    x = cx + (cos(boundaryRad) * outerRadius).toFloat(),
                    y = cy + (sin(boundaryRad) * outerRadius).toFloat(),
                )
                drawLine(
                    color = Color(0x55FFFFFF),
                    start = startPt,
                    end = endPt,
                    strokeWidth = 1.2.dp.toPx(),
                )
            }

            // Outer ring border
            drawCircle(
                color = tokens.accentPrimary.copy(alpha = 0.78f),
                radius = outerRadius,
                center = Offset(cx, cy),
                style = Stroke(width = 1.6.dp.toPx()),
            )

            // Highlight arc border on active sector
            if (state.activeSectorIndex in slots.indices) {
                val startAngle = -90f - sweepDeg / 2f + state.activeSectorIndex * sweepDeg
                drawArc(
                    color = tokens.accentPrimary,
                    startAngle = startAngle,
                    sweepAngle = sweepDeg,
                    useCenter = false,
                    topLeft = outerTopLeft,
                    size = outerSize,
                    style = Stroke(width = 3.dp.toPx()),
                )
            }

            // Center cancel ring
            val cancelHighlighted = state.activeSectorIndex < 0
            drawCircle(
                color = if (cancelHighlighted) Color(0xE0334155) else Color(0xE00F172A),
                radius = innerRadius,
                center = Offset(cx, cy),
                style = Fill,
            )
            drawCircle(
                color = if (cancelHighlighted) tokens.statusWarn else Color(0x77FFFFFF),
                radius = innerRadius,
                center = Offset(cx, cy),
                style = Stroke(width = if (cancelHighlighted) 1.8.dp.toPx() else 1.2.dp.toPx()),
            )
        }

        // Center cancel label
        val cancelBoxSizePx = with(density) { 48.dp.toPx() }
        Box(
            modifier = Modifier
                .offset {
                    IntOffset(
                        x = (state.centerX - cancelBoxSizePx / 2f).roundToInt(),
                        y = (state.centerY - cancelBoxSizePx / 2f).roundToInt(),
                    )
                }
                .size(48.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = "取消",
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.SemiBold,
                color = if (state.activeSectorIndex < 0) tokens.statusWarn else Color(0xFF94A3B8),
                maxLines = 1,
            )
        }

        // Sector labels positioned around the ring
        val slotBoxWidthPx = with(density) { 64.dp.toPx() }
        val slotBoxHeightPx = with(density) { 36.dp.toPx() }
        slots.forEachIndexed { index, slot ->
            val midAngleRad = Math.toRadians((-90f + index * sweepDeg).toDouble())
            val lx = state.centerX + (cos(midAngleRad) * labelRadius).toFloat()
            val ly = state.centerY + (sin(midAngleRad) * labelRadius).toFloat()
            val isSelected = index == state.activeSectorIndex

            Box(
                modifier = Modifier
                    .offset {
                        IntOffset(
                            x = (lx - slotBoxWidthPx / 2f).roundToInt(),
                            y = (ly - slotBoxHeightPx / 2f).roundToInt(),
                        )
                    }
                    .size(width = 64.dp, height = 36.dp),
                contentAlignment = Alignment.Center,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(
                        text = slot.label,
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                        color = Color.White,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val summary = MacroEngine.formatKeyCodesSummary(slot.codes)
                    if (summary.isNotEmpty() && !summary.equals(slot.label, ignoreCase = true)) {
                        Text(
                            text = summary,
                            fontSize = 9.sp,
                            lineHeight = 10.sp,
                            color = if (isSelected) Color.White else Color(0xFFCBD5E1),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}

private enum class ButtonActionEditorTab(val label: String) {
    KEY("单键"),
    SHORTCUT("组合键"),
    MOUSE("鼠标"),
    MACRO("宏"),
}

private data class WheelSlotDraft(
    val id: String,
    val label: String,
    val expr: String,
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ControlPropertyEditorDialog(
    control: KeyMappingControl,
    namedShortcuts: List<NamedRemoteShortcut>,
    onSave: (KeyMappingControl) -> Unit,
    onDelete: () -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    var labelDraft by remember(control.id) { mutableStateOf(control.label) }
    var sizeDraft by remember(control.id) { mutableFloatStateOf(control.sizeDp) }
    var errorText by remember(control.id) { mutableStateOf<String?>(null) }

    // Button-specific drafts
    val initialButtonAction = (control as? KeyMappingControl.Button)?.action
    var actionTab by remember(control.id) {
        mutableStateOf(
            when (initialButtonAction) {
                is KeyMappingButtonAction.Key -> ButtonActionEditorTab.KEY
                is KeyMappingButtonAction.Shortcut -> ButtonActionEditorTab.SHORTCUT
                is KeyMappingButtonAction.Mouse -> ButtonActionEditorTab.MOUSE
                is KeyMappingButtonAction.Macro -> ButtonActionEditorTab.MACRO
                null -> ButtonActionEditorTab.KEY
            },
        )
    }
    var keyCodeDraft by remember(control.id) {
        mutableStateOf((initialButtonAction as? KeyMappingButtonAction.Key)?.code ?: "Space")
    }
    var keyHoldDraft by remember(control.id) {
        mutableStateOf((initialButtonAction as? KeyMappingButtonAction.Key)?.hold ?: true)
    }
    var shortcutExprDraft by remember(control.id) {
        mutableStateOf(
            (initialButtonAction as? KeyMappingButtonAction.Shortcut)
                ?.let { MacroEngine.formatKeyCodesSummary(it.codes) }
                ?: "Ctrl+C",
        )
    }
    var mouseButtonDraft by remember(control.id) {
        mutableStateOf((initialButtonAction as? KeyMappingButtonAction.Mouse)?.button ?: KeyMappingMouseButton.LEFT)
    }
    var mouseHoldDraft by remember(control.id) {
        mutableStateOf((initialButtonAction as? KeyMappingButtonAction.Mouse)?.hold ?: true)
    }
    var macroIdDraft by remember(control.id) {
        mutableStateOf(
            (initialButtonAction as? KeyMappingButtonAction.Macro)?.macroId
                ?: namedShortcuts.firstOrNull { it.kind == NamedShortcutKind.MACRO }?.id
                ?: namedShortcuts.firstOrNull()?.id
                ?: "",
        )
    }

    // Joystick-specific drafts
    val initialJoy = control as? KeyMappingControl.Joystick
    var upDraft by remember(control.id) { mutableStateOf(initialJoy?.upCode ?: "KeyW") }
    var downDraft by remember(control.id) { mutableStateOf(initialJoy?.downCode ?: "KeyS") }
    var leftDraft by remember(control.id) { mutableStateOf(initialJoy?.leftCode ?: "KeyA") }
    var rightDraft by remember(control.id) { mutableStateOf(initialJoy?.rightCode ?: "KeyD") }
    var deadzoneDraft by remember(control.id) {
        mutableFloatStateOf(initialJoy?.deadzone ?: KeyMappingModel.DEFAULT_DEADZONE)
    }

    // Wheel-specific drafts
    val initialWheel = control as? KeyMappingControl.Wheel
    val wheelSlots = remember(control.id) {
        mutableStateListOf<WheelSlotDraft>().apply {
            val existing = initialWheel?.slots.orEmpty()
            existing.forEach { slot ->
                add(
                    WheelSlotDraft(
                        id = slot.id,
                        label = slot.label,
                        expr = MacroEngine.formatKeyCodesSummary(slot.codes),
                    ),
                )
            }
        }
    }

    val titleText = when (control) {
        is KeyMappingControl.Button -> "编辑虚拟按键"
        is KeyMappingControl.Joystick -> "编辑虚拟摇杆"
        is KeyMappingControl.Wheel -> "编辑技能轮盘"
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(text = titleText, style = MaterialTheme.typography.titleMedium)
                TextButton(
                    onClick = onDelete,
                    colors = ButtonDefaults.textButtonColors(contentColor = tokens.statusDanger),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.DeleteOutline,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(modifier = Modifier.width(3.dp))
                    Text("删除控件")
                }
            }
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = labelDraft,
                    onValueChange = {
                        labelDraft = it.take(24)
                        errorText = null
                    },
                    label = { Text("显示名称") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = "控件尺寸",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.textPrimary,
                    )
                    Text(
                        text = "${sizeDraft.roundToInt()} dp",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.accentPrimary,
                    )
                }
                Slider(
                    value = sizeDraft.coerceIn(KeyMappingModel.MIN_SIZE_DP, KeyMappingModel.MAX_SIZE_DP),
                    onValueChange = { sizeDraft = it.roundToInt().toFloat() },
                    valueRange = KeyMappingModel.MIN_SIZE_DP..KeyMappingModel.MAX_SIZE_DP,
                )

                HorizontalDivider(color = tokens.borderSubtle)

                when (control) {
                    is KeyMappingControl.Button -> {
                        Text(
                            text = "触发动作类型",
                            style = MaterialTheme.typography.labelLarge,
                            color = tokens.textPrimary,
                        )
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            ButtonActionEditorTab.entries.forEach { tab ->
                                FilterChip(
                                    selected = actionTab == tab,
                                    onClick = {
                                        actionTab = tab
                                        errorText = null
                                    },
                                    label = { Text(tab.label) },
                                    colors = FilterChipDefaults.filterChipColors(
                                        selectedContainerColor = tokens.accentPrimary.copy(alpha = 0.18f),
                                        selectedLabelColor = tokens.accentPrimary,
                                    ),
                                )
                            }
                        }

                        when (actionTab) {
                            ButtonActionEditorTab.KEY -> {
                                OutlinedTextField(
                                    value = keyCodeDraft,
                                    onValueChange = {
                                        keyCodeDraft = it
                                        errorText = null
                                    },
                                    label = { Text("按键（如 Space、KeyE、Shift、F1）") },
                                    singleLine = true,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .horizontalScroll(rememberScrollState()),
                                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                                ) {
                                    KeyMappingModel.COMMON_BINDABLE_KEYS.forEach { (display, code) ->
                                        FilterChip(
                                            selected = keyCodeDraft.equals(code, ignoreCase = true),
                                            onClick = {
                                                keyCodeDraft = code
                                                errorText = null
                                            },
                                            label = { Text(display) },
                                        )
                                    }
                                }
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text("按住持续触发", style = MaterialTheme.typography.bodyMedium)
                                        Text(
                                            text = "开启后按下即持续按住，松开时抬起；关闭则点按一次",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = tokens.textSecondary,
                                        )
                                    }
                                    Switch(
                                        checked = keyHoldDraft,
                                        onCheckedChange = { keyHoldDraft = it },
                                    )
                                }
                            }

                            ButtonActionEditorTab.SHORTCUT -> {
                                OutlinedTextField(
                                    value = shortcutExprDraft,
                                    onValueChange = {
                                        shortcutExprDraft = it
                                        errorText = null
                                    },
                                    label = { Text("组合快捷键表达式（如 Ctrl+Shift+S）") },
                                    singleLine = true,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                                val parsedPreview = remember(shortcutExprDraft) {
                                    MacroEngine.parseKeyCodesExpression(shortcutExprDraft)
                                }
                                if (parsedPreview.isNotEmpty()) {
                                    Text(
                                        text = "解析预览：${MacroEngine.formatKeyCodesSummary(parsedPreview)}",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = tokens.accentPrimary,
                                    )
                                }
                            }

                            ButtonActionEditorTab.MOUSE -> {
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp),
                                ) {
                                    KeyMappingMouseButton.entries.forEach { btn ->
                                        FilterChip(
                                            selected = mouseButtonDraft == btn,
                                            onClick = { mouseButtonDraft = btn },
                                            label = { Text(formatMouseButtonLabel(btn)) },
                                            colors = FilterChipDefaults.filterChipColors(
                                                selectedContainerColor = tokens.accentPrimary.copy(alpha = 0.18f),
                                                selectedLabelColor = tokens.accentPrimary,
                                            ),
                                        )
                                    }
                                }
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text("按住持续按下", style = MaterialTheme.typography.bodyMedium)
                                        Text(
                                            text = "关闭则在按下时发送一次点击",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = tokens.textSecondary,
                                        )
                                    }
                                    Switch(
                                        checked = mouseHoldDraft,
                                        onCheckedChange = { mouseHoldDraft = it },
                                    )
                                }
                            }

                            ButtonActionEditorTab.MACRO -> {
                                if (namedShortcuts.isEmpty()) {
                                    Text(
                                        text = "尚未创建命名快捷键或宏，请先在「控制中心 -> 快捷指令」中添加。",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = tokens.textSecondary,
                                    )
                                } else {
                                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                        namedShortcuts.forEach { sc ->
                                            val selected = macroIdDraft == sc.id
                                            Surface(
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .clickable {
                                                        macroIdDraft = sc.id
                                                        errorText = null
                                                    },
                                                shape = RoundedCornerShape(8.dp),
                                                color = if (selected) {
                                                    tokens.accentPrimary.copy(alpha = 0.16f)
                                                } else {
                                                    tokens.elevated
                                                },
                                                border = BorderStroke(
                                                    1.dp,
                                                    if (selected) tokens.accentPrimary else tokens.borderSubtle,
                                                ),
                                            ) {
                                                Row(
                                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.SpaceBetween,
                                                ) {
                                                    Text(
                                                        text = sc.name,
                                                        style = MaterialTheme.typography.bodyMedium,
                                                        color = if (selected) tokens.accentPrimary else tokens.textPrimary,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                        modifier = Modifier.weight(1f),
                                                    )
                                                    Spacer(modifier = Modifier.width(6.dp))
                                                    Text(
                                                        text = if (sc.kind == NamedShortcutKind.MACRO) {
                                                            "${sc.steps.size}步宏"
                                                        } else {
                                                            MacroEngine.formatKeyCodesSummary(sc.codes)
                                                        },
                                                        style = MaterialTheme.typography.labelSmall,
                                                        color = tokens.textSecondary,
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    is KeyMappingControl.Joystick -> {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            OutlinedButton(
                                onClick = {
                                    upDraft = "KeyW"
                                    downDraft = "KeyS"
                                    leftDraft = "KeyA"
                                    rightDraft = "KeyD"
                                    errorText = null
                                },
                                shape = RoundedCornerShape(8.dp),
                            ) {
                                Text("WASD 预设")
                            }
                            OutlinedButton(
                                onClick = {
                                    upDraft = "ArrowUp"
                                    downDraft = "ArrowDown"
                                    leftDraft = "ArrowLeft"
                                    rightDraft = "ArrowRight"
                                    errorText = null
                                },
                                shape = RoundedCornerShape(8.dp),
                            ) {
                                Text("方向键预设")
                            }
                        }

                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedTextField(
                                value = upDraft,
                                onValueChange = { upDraft = it; errorText = null },
                                label = { Text("上方向键") },
                                singleLine = true,
                                modifier = Modifier.weight(1f),
                            )
                            OutlinedTextField(
                                value = downDraft,
                                onValueChange = { downDraft = it; errorText = null },
                                label = { Text("下方向键") },
                                singleLine = true,
                                modifier = Modifier.weight(1f),
                            )
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedTextField(
                                value = leftDraft,
                                onValueChange = { leftDraft = it; errorText = null },
                                label = { Text("左方向键") },
                                singleLine = true,
                                modifier = Modifier.weight(1f),
                            )
                            OutlinedTextField(
                                value = rightDraft,
                                onValueChange = { rightDraft = it; errorText = null },
                                label = { Text("右方向键") },
                                singleLine = true,
                                modifier = Modifier.weight(1f),
                            )
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("中心死区", style = MaterialTheme.typography.bodyMedium)
                            Text(
                                text = "${(deadzoneDraft * 100).roundToInt()}%",
                                style = MaterialTheme.typography.labelLarge,
                                color = tokens.accentPrimary,
                            )
                        }
                        Slider(
                            value = deadzoneDraft.coerceIn(
                                KeyMappingModel.MIN_DEADZONE,
                                KeyMappingModel.MAX_DEADZONE,
                            ),
                            onValueChange = { deadzoneDraft = it },
                            valueRange = KeyMappingModel.MIN_DEADZONE..KeyMappingModel.MAX_DEADZONE,
                        )
                    }

                    is KeyMappingControl.Wheel -> {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(
                                text = "轮盘槽位 (${wheelSlots.size}/${KeyMappingModel.MAX_WHEEL_SLOTS})",
                                style = MaterialTheme.typography.labelLarge,
                                color = tokens.textPrimary,
                            )
                            if (wheelSlots.size < KeyMappingModel.MAX_WHEEL_SLOTS) {
                                TextButton(
                                    onClick = {
                                        val nextIdx = wheelSlots.size + 1
                                        wheelSlots.add(
                                            WheelSlotDraft(
                                                id = "slot-${System.currentTimeMillis()}-$nextIdx",
                                                label = "$nextIdx",
                                                expr = "Digit${nextIdx.coerceAtMost(9)}",
                                            ),
                                        )
                                        errorText = null
                                    },
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Add,
                                        contentDescription = null,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Text("添加槽位")
                                }
                            }
                        }

                        wheelSlots.forEachIndexed { idx, slotDraft ->
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                OutlinedTextField(
                                    value = slotDraft.label,
                                    onValueChange = { nextLabel ->
                                        wheelSlots[idx] = slotDraft.copy(label = nextLabel.take(16))
                                        errorText = null
                                    },
                                    label = { Text("名称${idx + 1}") },
                                    singleLine = true,
                                    modifier = Modifier.weight(0.9f),
                                )
                                OutlinedTextField(
                                    value = slotDraft.expr,
                                    onValueChange = { nextExpr ->
                                        wheelSlots[idx] = slotDraft.copy(expr = nextExpr)
                                        errorText = null
                                    },
                                    label = { Text("按键/组合") },
                                    singleLine = true,
                                    modifier = Modifier.weight(1.2f),
                                )
                                IconButton(
                                    onClick = {
                                        if (wheelSlots.size > KeyMappingModel.MIN_WHEEL_SLOTS) {
                                            wheelSlots.removeAt(idx)
                                            errorText = null
                                        }
                                    },
                                    enabled = wheelSlots.size > KeyMappingModel.MIN_WHEEL_SLOTS,
                                    modifier = Modifier.size(32.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.DeleteOutline,
                                        contentDescription = "删除槽位",
                                        tint = if (wheelSlots.size > KeyMappingModel.MIN_WHEEL_SLOTS) {
                                            tokens.statusDanger
                                        } else {
                                            tokens.textSecondary.copy(alpha = 0.4f)
                                        },
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                        }
                    }
                }

                if (!errorText.isNullOrBlank()) {
                    Text(
                        text = errorText.orEmpty(),
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.statusDanger,
                    )
                }
            }
        },
        confirmButton = {
            Button(
                onClick = {
                    val cleanLabel = labelDraft.trim()
                    if (cleanLabel.isEmpty()) {
                        errorText = "控件名称不能为空"
                        return@Button
                    }
                    val safeSize = sizeDraft
                        .coerceIn(KeyMappingModel.MIN_SIZE_DP, KeyMappingModel.MAX_SIZE_DP)
                        .roundToInt()
                        .toFloat()

                    val updated: KeyMappingControl? = when (control) {
                        is KeyMappingControl.Button -> {
                            val action = when (actionTab) {
                                ButtonActionEditorTab.KEY -> {
                                    val resolved = resolveSingleKeyCode(keyCodeDraft)
                                    if (resolved == null) {
                                        errorText = "无法识别按键「$keyCodeDraft」"
                                        null
                                    } else {
                                        KeyMappingButtonAction.Key(code = resolved, hold = keyHoldDraft)
                                    }
                                }

                                ButtonActionEditorTab.SHORTCUT -> {
                                    val codes = MacroEngine.parseKeyCodesExpression(shortcutExprDraft)
                                    if (codes.isEmpty()) {
                                        errorText = "组合快捷键格式无效，请使用如 Ctrl+Shift+S"
                                        null
                                    } else {
                                        KeyMappingButtonAction.Shortcut(codes = codes)
                                    }
                                }

                                ButtonActionEditorTab.MOUSE -> {
                                    KeyMappingButtonAction.Mouse(
                                        button = mouseButtonDraft,
                                        hold = mouseHoldDraft,
                                    )
                                }

                                ButtonActionEditorTab.MACRO -> {
                                    if (macroIdDraft.isBlank()) {
                                        errorText = "请选择要绑定的快捷键或宏"
                                        null
                                    } else {
                                        KeyMappingButtonAction.Macro(macroId = macroIdDraft)
                                    }
                                }
                            }
                            action?.let {
                                control.copy(label = cleanLabel, sizeDp = safeSize, action = it)
                            }
                        }

                        is KeyMappingControl.Joystick -> {
                            val u = resolveSingleKeyCode(upDraft)
                            val d = resolveSingleKeyCode(downDraft)
                            val l = resolveSingleKeyCode(leftDraft)
                            val r = resolveSingleKeyCode(rightDraft)
                            if (u == null || d == null || l == null || r == null) {
                                errorText = "方向键配置无效，请填写合法按键（如 W / ArrowUp）"
                                null
                            } else {
                                control.copy(
                                    label = cleanLabel,
                                    sizeDp = safeSize,
                                    upCode = u,
                                    downCode = d,
                                    leftCode = l,
                                    rightCode = r,
                                    deadzone = deadzoneDraft.coerceIn(
                                        KeyMappingModel.MIN_DEADZONE,
                                        KeyMappingModel.MAX_DEADZONE,
                                    ),
                                )
                            }
                        }

                        is KeyMappingControl.Wheel -> {
                            if (wheelSlots.size !in KeyMappingModel.MIN_WHEEL_SLOTS..KeyMappingModel.MAX_WHEEL_SLOTS) {
                                errorText = "轮盘需要 ${KeyMappingModel.MIN_WHEEL_SLOTS}~${KeyMappingModel.MAX_WHEEL_SLOTS} 个槽位"
                                null
                            } else {
                                val resolvedSlots = ArrayList<KeyMappingWheelSlot>(wheelSlots.size)
                                var slotErr: String? = null
                                for ((i, draft) in wheelSlots.withIndex()) {
                                    val sLabel = draft.label.trim()
                                    if (sLabel.isEmpty()) {
                                        slotErr = "第 ${i + 1} 个槽位名称不能为空"
                                        break
                                    }
                                    val codes = MacroEngine.parseKeyCodesExpression(draft.expr)
                                    if (codes.isEmpty()) {
                                        slotErr = "第 ${i + 1} 个槽位按键表达式「${draft.expr}」无效"
                                        break
                                    }
                                    resolvedSlots.add(
                                        KeyMappingWheelSlot(
                                            id = draft.id,
                                            label = sLabel,
                                            codes = codes,
                                        ),
                                    )
                                }
                                if (slotErr != null) {
                                    errorText = slotErr
                                    null
                                } else {
                                    control.copy(
                                        label = cleanLabel,
                                        sizeDp = safeSize,
                                        slots = resolvedSlots,
                                    )
                                }
                            }
                        }
                    }

                    if (updated != null) {
                        onSave(updated)
                    }
                },
                colors = ButtonDefaults.buttonColors(
                    containerColor = tokens.accentPrimary,
                    contentColor = tokens.accentForeground,
                ),
            ) {
                Text("保存")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        },
    )
}

@Composable
private fun ProfileJsonImportExportDialog(
    activeProfile: KeyMappingProfile,
    onImportProfile: (String) -> Result<KeyMappingProfile>,
    onDismiss: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    val context = LocalContext.current
    val exportedJson = remember(activeProfile) {
        KeyMappingModel.exportProfileJson(activeProfile)
    }

    var importInput by remember { mutableStateOf("") }
    var feedbackMessage by remember { mutableStateOf<String?>(null) }
    var isError by remember { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("键位方案 JSON 导入 / 导出") },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    text = "当前方案：${activeProfile.name}（与 Telekin Web 互通）",
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.textPrimary,
                )
                OutlinedButton(
                    onClick = {
                        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                        cm?.setPrimaryClip(ClipData.newPlainText("TelekinKeymap", exportedJson))
                        isError = false
                        feedbackMessage = "已复制当前方案 JSON 到剪贴板"
                    },
                    shape = RoundedCornerShape(10.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ContentCopy,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("复制当前方案导出 JSON")
                }

                HorizontalDivider(color = tokens.borderSubtle)

                OutlinedTextField(
                    value = importInput,
                    onValueChange = {
                        importInput = it
                        if (isError) feedbackMessage = null
                    },
                    label = { Text("粘贴要导入的键位配置 JSON") },
                    minLines = 3,
                    maxLines = 6,
                    modifier = Modifier.fillMaxWidth(),
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedButton(
                        onClick = {
                            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                            val text = cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString()
                            if (!text.isNullOrBlank()) {
                                importInput = text
                                isError = false
                                feedbackMessage = null
                            } else {
                                isError = true
                                feedbackMessage = "剪贴板为空"
                            }
                        },
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.ContentPaste,
                            contentDescription = null,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(modifier = Modifier.width(4.dp))
                        Text("粘贴")
                    }
                    Button(
                        onClick = {
                            val res = onImportProfile(importInput)
                            res.onSuccess { imported ->
                                isError = false
                                feedbackMessage = "已成功导入并切换至方案「${imported.name}」"
                            }.onFailure { err ->
                                isError = true
                                feedbackMessage = err.message ?: "键位 JSON 导入失败"
                            }
                        },
                        shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = tokens.accentPrimary,
                            contentColor = tokens.accentForeground,
                        ),
                        modifier = Modifier.weight(1f),
                    ) {
                        Text("导入并应用")
                    }
                }

                if (!feedbackMessage.isNullOrBlank()) {
                    Text(
                        text = feedbackMessage.orEmpty(),
                        style = MaterialTheme.typography.labelSmall,
                        color = if (isError) tokens.statusDanger else tokens.statusOk,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text("关闭")
            }
        },
    )
}

private fun Modifier.editControlGesture(
    key1: Any,
    containerSize: IntSize,
    onDragDelta: (dxFrac: Float, dyFrac: Float) -> Unit,
    onDragEnd: () -> Unit,
    onTap: () -> Unit,
): Modifier = pointerInput(key1, containerSize) {
    val touchSlop = viewConfiguration.touchSlop
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false)
        down.consume()
        val pointerId = down.id
        var dragging = false
        var totalDx = 0f
        var totalDy = 0f
        try {
            while (true) {
                val event = awaitPointerEvent()
                val change = event.changes.firstOrNull { it.id == pointerId } ?: break
                if (!change.pressed) {
                    change.consume()
                    if (dragging) {
                        onDragEnd()
                    } else {
                        onTap()
                    }
                    break
                }
                val delta = change.positionChange()
                totalDx += delta.x
                totalDy += delta.y
                if (!dragging && hypot(totalDx, totalDy) > touchSlop) {
                    dragging = true
                }
                if (dragging && (delta.x != 0f || delta.y != 0f)) {
                    change.consume()
                    val w = containerSize.width.coerceAtLeast(1).toFloat()
                    val h = containerSize.height.coerceAtLeast(1).toFloat()
                    onDragDelta(delta.x / w, delta.y / h)
                }
            }
        } catch (e: CancellationException) {
            if (dragging) {
                onDragEnd()
            }
            throw e
        }
    }
}

private fun moveControlClamped(
    control: KeyMappingControl,
    dxFrac: Float,
    dyFrac: Float,
): KeyMappingControl {
    val nextX = (control.xFrac + dxFrac).coerceIn(KeyMappingModel.MIN_COORD, KeyMappingModel.MAX_COORD)
    val nextY = (control.yFrac + dyFrac).coerceIn(KeyMappingModel.MIN_COORD, KeyMappingModel.MAX_COORD)
    return when (control) {
        is KeyMappingControl.Button -> control.copy(xFrac = nextX, yFrac = nextY)
        is KeyMappingControl.Joystick -> control.copy(xFrac = nextX, yFrac = nextY)
        is KeyMappingControl.Wheel -> control.copy(xFrac = nextX, yFrac = nextY)
    }
}

private fun resolveSingleKeyCode(raw: String): String? {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return null
    val parsed = MacroEngine.parseKeyCodesExpression(trimmed)
    return parsed.singleOrNull()
}

private fun formatMouseButtonShort(button: KeyMappingMouseButton): String = when (button) {
    KeyMappingMouseButton.LEFT -> "LMB"
    KeyMappingMouseButton.RIGHT -> "RMB"
    KeyMappingMouseButton.MIDDLE -> "MMB"
    KeyMappingMouseButton.BACK -> "MB4"
    KeyMappingMouseButton.FORWARD -> "MB5"
}

private fun formatMouseButtonLabel(button: KeyMappingMouseButton): String = when (button) {
    KeyMappingMouseButton.LEFT -> "左键 (LMB)"
    KeyMappingMouseButton.RIGHT -> "右键 (RMB)"
    KeyMappingMouseButton.MIDDLE -> "中键 (MMB)"
    KeyMappingMouseButton.BACK -> "侧键后退"
    KeyMappingMouseButton.FORWARD -> "侧键前进"
}
