package com.bugyuan64.telekin.ui.overlay

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface

/**
 * Translucent hand-drawn floating mouse controls:
 * - Bottom round `L` / `M` / `R` press-and-release buttons (supports press-and-hold dragging).
 * - Right-edge vertical scroll wheel track.
 *
 * Empty areas do not consume touches so gestures pass straight through to the video stage.
 */
@Composable
fun FloatingMouseOverlay(
    onMouseButton: (PointerButton, Boolean) -> Unit,
    onScrollVertical: (Float) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val density = LocalDensity.current.density
    val latestOnScroll by rememberUpdatedState(onScrollVertical)
    var scrollActive by remember { mutableStateOf(false) }
    val trackFill by animateColorAsState(
        targetValue = if (scrollActive) tokens.accentPrimary else tokens.surface,
        animationSpec = tween(durationMillis = 140, easing = FastOutSlowInEasing),
        label = "scroll-track-fill",
    )
    val trackTint by animateColorAsState(
        targetValue = if (scrollActive) tokens.accentForeground else tokens.textPrimary,
        animationSpec = tween(durationMillis = 140, easing = FastOutSlowInEasing),
        label = "scroll-track-tint",
    )

    Box(modifier = modifier.fillMaxSize()) {
        // Bottom L / M / R mouse buttons
        Row(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
                .padding(bottom = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FloatingMouseButton(
                label = "L",
                button = PointerButton.LEFT,
                sizeDp = 54f,
                onMouseButton = onMouseButton,
            )
            FloatingMouseButton(
                label = "M",
                button = PointerButton.MIDDLE,
                sizeDp = 44f,
                onMouseButton = onMouseButton,
            )
            FloatingMouseButton(
                label = "R",
                button = PointerButton.RIGHT,
                sizeDp = 54f,
                onMouseButton = onMouseButton,
            )
        }

        // Right-edge vertical scroll track
        Box(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 10.dp)
                .width(38.dp)
                .height(174.dp)
                .inkSurface(
                    fill = trackFill,
                    borderColor = tokens.textPrimary,
                    borderWidth = 2.2.dp,
                    radius = 19.dp,
                    seed = 27,
                    wobble = 0.8.dp,
                )
                .pointerInput(density) {
                    detectVerticalDragGestures(
                        onDragStart = { scrollActive = true },
                        onDragEnd = { scrollActive = false },
                        onDragCancel = { scrollActive = false },
                        onVerticalDrag = { change, dragAmountPx ->
                            change.consume()
                            val deltaDp = dragAmountPx / density.coerceAtLeast(1f)
                            if (deltaDp != 0f) {
                                latestOnScroll(deltaDp * SCROLL_TRACK_GAIN)
                            }
                        },
                    )
                }
                .semantics { contentDescription = "滚轮拖动条" },
        ) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(vertical = 10.dp),
                verticalArrangement = Arrangement.SpaceBetween,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                InkIcon(
                    icon = LucideIcons.ChevronUp,
                    contentDescription = "向上滚动",
                    tint = trackTint,
                    size = 18.dp,
                )
                Text(
                    text = "滚\n轮",
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = trackTint,
                    textAlign = TextAlign.Center,
                )
                InkIcon(
                    icon = LucideIcons.ChevronDown,
                    contentDescription = "向下滚动",
                    tint = trackTint,
                    size = 18.dp,
                )
            }
        }
    }
}

/** 常驻触控板快捷按键：点击/按住分别发送右键与中键（按下鼠标滚轮）。 */
@Composable
fun TrackpadMouseButtons(
    onMouseButton: (PointerButton, Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FloatingMouseButton(
            label = "中键",
            button = PointerButton.MIDDLE,
            sizeDp = 52f,
            onMouseButton = onMouseButton,
        )
        FloatingMouseButton(
            label = "右键",
            button = PointerButton.RIGHT,
            sizeDp = 58f,
            onMouseButton = onMouseButton,
        )
    }
}

@Composable
private fun FloatingMouseButton(
    label: String,
    button: PointerButton,
    sizeDp: Float,
    onMouseButton: (PointerButton, Boolean) -> Unit,
) {
    val tokens = TelekinTheme.tokens
    val latestCallback by rememberUpdatedState(onMouseButton)
    var pressed by remember { mutableStateOf(false) }
    val scale by animateFloatAsState(
        targetValue = if (pressed) 0.92f else 1f,
        animationSpec = tween(durationMillis = 110, easing = FastOutSlowInEasing),
        label = "mouse-button-press",
    )
    val fill by animateColorAsState(
        targetValue = if (pressed) tokens.accentPrimary else tokens.surface,
        animationSpec = tween(durationMillis = 130, easing = FastOutSlowInEasing),
        label = "mouse-button-fill",
    )
    val fg by animateColorAsState(
        targetValue = if (pressed) tokens.accentForeground else tokens.textPrimary,
        animationSpec = tween(durationMillis = 130, easing = FastOutSlowInEasing),
        label = "mouse-button-fg",
    )

    DisposableEffect(button) {
        onDispose {
            if (pressed) {
                pressed = false
                latestCallback(button, false)
            }
        }
    }

    Box(
        modifier = Modifier
            .size(sizeDp.dp)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .inkSurface(
                fill = fill,
                borderColor = tokens.textPrimary,
                borderWidth = if (pressed) 2.8.dp else 2.2.dp,
                radius = (sizeDp / 2f).dp,
                seed = label.hashCode(),
                wobble = 0.9.dp,
            )
            .pointerInput(button) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    pressed = true
                    latestCallback(button, true)
                    try {
                        waitForUpOrCancellation()
                    } finally {
                        if (pressed) {
                            pressed = false
                            latestCallback(button, false)
                        }
                    }
                }
            }
            .semantics { contentDescription = "$label 鼠标按键" },
        contentAlignment = Alignment.Center,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            InkIcon(
                icon = if (pressed) LucideIcons.MousePointerClick else mouseButtonIcon(button),
                contentDescription = null,
                tint = fg,
                size = 15.dp,
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.Bold,
                color = fg,
            )
        }
    }
}

private fun mouseButtonIcon(button: PointerButton): androidx.compose.ui.graphics.vector.ImageVector = when (button) {
    PointerButton.LEFT -> LucideIcons.MouseLeft
    PointerButton.RIGHT -> LucideIcons.MouseRight
    PointerButton.MIDDLE -> LucideIcons.Mouse
}

private const val SCROLL_TRACK_GAIN = 2.4f
