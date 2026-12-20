package com.bugyuan64.telekin.ui.overlay

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.ui.theme.InkButton
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkIconButton
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface

private data class VirtualKeySpec(
    val label: String,
    val webCode: String,
)

private val MODIFIER_KEYS = listOf(
    VirtualKeySpec("Ctrl", "ControlLeft"),
    VirtualKeySpec("Alt", "AltLeft"),
    VirtualKeySpec("Shift", "ShiftLeft"),
    VirtualKeySpec("Win", "MetaLeft"),
)

private val PRIMARY_PC_KEYS = listOf(
    VirtualKeySpec("Esc", "Escape"),
    VirtualKeySpec("Tab", "Tab"),
    VirtualKeySpec("⌫", "Backspace"),
    VirtualKeySpec("Del", "Delete"),
    VirtualKeySpec("Enter", "Enter"),
    VirtualKeySpec("Space", "Space"),
    VirtualKeySpec("←", "ArrowLeft"),
    VirtualKeySpec("↑", "ArrowUp"),
    VirtualKeySpec("↓", "ArrowDown"),
    VirtualKeySpec("→", "ArrowRight"),
)

private val FUNCTION_AND_NAV_KEYS = listOf(
    VirtualKeySpec("F1", "F1"),
    VirtualKeySpec("F2", "F2"),
    VirtualKeySpec("F3", "F3"),
    VirtualKeySpec("F4", "F4"),
    VirtualKeySpec("F5", "F5"),
    VirtualKeySpec("F6", "F6"),
    VirtualKeySpec("F7", "F7"),
    VirtualKeySpec("F8", "F8"),
    VirtualKeySpec("F9", "F9"),
    VirtualKeySpec("F10", "F10"),
    VirtualKeySpec("F11", "F11"),
    VirtualKeySpec("F12", "F12"),
    VirtualKeySpec("Home", "Home"),
    VirtualKeySpec("End", "End"),
    VirtualKeySpec("PgUp", "PageUp"),
    VirtualKeySpec("PgDn", "PageDown"),
    VirtualKeySpec("PrtSc", "PrintScreen"),
)

/**
 * Compact hand-drawn paper PC keyboard toolbar + IME text direct-commit bar for Chinese/Unicode typing.
 * Supports sticky toggleable modifiers (`Ctrl`, `Alt`, `Shift`, `Win`), `F1`–`F12`, navigation
 * arrows, and safe modifier release on dismiss.
 */
@Composable
fun PcKeyboardOverlay(
    onKey: (webCode: String, pressed: Boolean) -> Unit,
    onSendText: (String) -> Unit,
    onReleaseAll: () -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    var imeText by rememberSaveable { mutableStateOf("") }
    val latchedModifiers = remember { mutableStateMapOf<String, Boolean>() }

    val latestOnKey by rememberUpdatedState(onKey)
    val latestReleaseAll by rememberUpdatedState(onReleaseAll)

    DisposableEffect(Unit) {
        onDispose {
            val activeMods = latchedModifiers.filterValues { it }.keys.toList()
            if (activeMods.isNotEmpty()) {
                activeMods.forEach { code -> latestOnKey(code, false) }
                latchedModifiers.clear()
                latestReleaseAll()
            }
        }
    }

    fun toggleModifier(code: String) {
        val next = !(latchedModifiers[code] ?: false)
        latchedModifiers[code] = next
        onKey(code, next)
    }

    fun tapPcKey(code: String) {
        onKey(code, true)
        onKey(code, false)
    }

    fun submitImeText() {
        val text = imeText
        if (text.isNotEmpty()) {
            onSendText(text)
            imeText = ""
        }
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .imePadding()
            .padding(horizontal = 10.dp, vertical = 8.dp)
            .inkSurface(
                fill = tokens.surface,
                borderColor = tokens.textPrimary,
                borderWidth = 2.4.dp,
                radius = 20.dp,
                seed = 8,
            )
            .padding(horizontal = 10.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // Row 1: Direct IME / Chinese text input + Send + Close
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedTextField(
                value = imeText,
                onValueChange = { imeText = it },
                placeholder = {
                    Text(
                        text = "输入中文或文本直接发送到 Windows...",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.textSecondary,
                    )
                },
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.textPrimary),
                shape = MaterialTheme.shapes.small,
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = tokens.accentPrimary,
                    unfocusedBorderColor = tokens.textPrimary.copy(alpha = 0.45f),
                    focusedContainerColor = tokens.surface,
                    unfocusedContainerColor = tokens.surface,
                    cursorColor = tokens.accentPrimary,
                    focusedTextColor = tokens.textPrimary,
                    unfocusedTextColor = tokens.textPrimary,
                    focusedPlaceholderColor = tokens.textSecondary,
                    unfocusedPlaceholderColor = tokens.textSecondary,
                ),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(onSend = { submitImeText() }),
                modifier = Modifier
                    .weight(1f)
                    .height(48.dp),
            )
            InkButton(
                text = "发送",
                onClick = { submitImeText() },
                enabled = imeText.isNotEmpty(),
                icon = LucideIcons.CornerDownLeft,
                seed = 7,
                modifier = Modifier.height(46.dp),
            )
            InkIconButton(
                icon = LucideIcons.X,
                contentDescription = "关闭键盘条",
                onClick = onClose,
                tint = tokens.textPrimary,
                size = 40.dp,
                bordered = true,
            )
        }

        // Row 2: Sticky modifiers + primary PC keys
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MODIFIER_KEYS.forEach { mod ->
                val latched = latchedModifiers[mod.webCode] == true
                PcKeyCap(
                    label = mod.label,
                    highlighted = latched,
                    onClick = { toggleModifier(mod.webCode) },
                )
            }
            Box(
                modifier = Modifier
                    .width(1.5.dp)
                    .height(22.dp)
                    .background(tokens.textPrimary.copy(alpha = 0.35f)),
            )
            PRIMARY_PC_KEYS.forEach { key ->
                PcKeyCap(
                    label = key.label,
                    highlighted = false,
                    onClick = { tapPcKey(key.webCode) },
                )
            }
        }

        // Row 3: F1-F12 + Home/End/PgUp/PgDn/PrtSc
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FUNCTION_AND_NAV_KEYS.forEach { key ->
                PcKeyCap(
                    label = key.label,
                    highlighted = false,
                    compact = true,
                    onClick = { tapPcKey(key.webCode) },
                )
            }
        }
    }
}

private fun arrowIconFor(label: String): ImageVector? = when (label) {
    "←" -> LucideIcons.ArrowLeft
    "↑" -> LucideIcons.ArrowUp
    "↓" -> LucideIcons.ArrowDown
    "→" -> LucideIcons.ArrowRight
    else -> null
}

@Composable
private fun PcKeyCap(
    label: String,
    highlighted: Boolean,
    compact: Boolean = false,
    onClick: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    val fill by animateColorAsState(
        targetValue = if (highlighted) tokens.accentPrimary else tokens.elevated,
        animationSpec = tween(durationMillis = 140, easing = FastOutSlowInEasing),
        label = "keycap-fill",
    )
    val fg by animateColorAsState(
        targetValue = if (highlighted) tokens.accentForeground else tokens.textPrimary,
        animationSpec = tween(durationMillis = 140, easing = FastOutSlowInEasing),
        label = "keycap-fg",
    )
    val arrowIcon = arrowIconFor(label)
    Box(
        modifier = Modifier
            .inkSurface(
                fill = fill,
                borderColor = tokens.textPrimary,
                borderWidth = if (highlighted) 2.4.dp else 1.8.dp,
                radius = 9.dp,
                seed = label.hashCode(),
                wobble = 0.6.dp,
            )
            .clickable(onClick = onClick)
            .padding(
                horizontal = if (compact) 9.dp else 11.dp,
                vertical = if (compact) 6.dp else 8.dp,
            ),
        contentAlignment = Alignment.Center,
    ) {
        if (arrowIcon != null) {
            InkIcon(
                icon = arrowIcon,
                contentDescription = label,
                tint = fg,
                size = if (compact) 14.dp else 16.dp,
            )
        } else {
            Text(
                text = label,
                style = if (compact) MaterialTheme.typography.labelSmall else MaterialTheme.typography.labelLarge,
                fontWeight = if (highlighted) FontWeight.Bold else FontWeight.Medium,
                color = fg,
            )
        }
    }
}
