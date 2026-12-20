package com.bugyuan64.telekin.ui.overlay

import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.ui.theme.TelekinTheme

private val OVERLAY_IDLE_BG = Color(0x9E1C1A17)
private val OVERLAY_BORDER = Color(0x4DFBFAF6)

/**
 * Translucent floating mouse controls:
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
        Surface(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 10.dp)
                .width(36.dp)
                .height(172.dp)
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
                },
            shape = RoundedCornerShape(999.dp),
            color = if (scrollActive) Color(0xFFFBFAF6).copy(alpha = 0.20f) else OVERLAY_IDLE_BG,
            border = BorderStroke(
                width = 1.dp,
                color = if (scrollActive) Color(0xFFFBFAF6) else OVERLAY_BORDER,
            ),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(vertical = 10.dp),
                verticalArrangement = Arrangement.SpaceBetween,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Icon(
                    imageVector = Icons.Rounded.KeyboardArrowUp,
                    contentDescription = "向上滚动",
                    tint = Color(0xFFF2EFE8),
                    modifier = Modifier.size(18.dp),
                )
                Text(
                    text = "滚\n轮",
                    style = MaterialTheme.typography.labelSmall,
                    color = Color(0xFFA29B90),
                )
                Icon(
                    imageVector = Icons.Rounded.KeyboardArrowDown,
                    contentDescription = "向下滚动",
                    tint = Color(0xFFF2EFE8),
                    modifier = Modifier.size(18.dp),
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

    DisposableEffect(button) {
        onDispose {
            if (pressed) {
                pressed = false
                latestCallback(button, false)
            }
        }
    }

    Surface(
        modifier = Modifier
            .size(sizeDp.dp)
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
            },
        shape = CircleShape,
        color = if (pressed) Color(0xFFFBFAF6).copy(alpha = 0.30f) else OVERLAY_IDLE_BG,
        border = BorderStroke(
            width = if (pressed) 2.dp else 1.dp,
            color = if (pressed) Color(0xFFFBFAF6) else OVERLAY_BORDER,
        ),
        shadowElevation = 4.dp,
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text(
                text = label,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.Bold,
                color = if (pressed) Color.White else Color(0xFFF2EFE8),
            )
        }
    }
}

private const val SCROLL_TRACK_GAIN = 2.4f
