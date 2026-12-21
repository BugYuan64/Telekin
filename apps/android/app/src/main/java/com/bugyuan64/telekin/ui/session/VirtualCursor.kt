package com.bugyuan64.telekin.ui.session

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import uniffi.telekin_core.FfiCursorShape

/**
 * 远端鼠标指针样式：与电脑同步光标形状（默认箭头 / 手型 / 文本 / 移动 / 十字 / 缩放），
 * 并在按住中键等鼠标按键时显示亮蓝按键徽标反馈。
 */
@Composable
fun VirtualCursorIndicator(
    shape: FfiCursorShape,
    pressedButtons: Set<PointerButton>,
    widthDp: Float,
    heightDp: Float,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val middlePressed = PointerButton.MIDDLE in pressedButtons
    val anyPressed = pressedButtons.isNotEmpty()
    val badgeSize = maxOf(widthDp * 1.45f, 30f).dp

    Box(
        modifier = modifier.size(width = widthDp.dp.coerceAtLeast(16.dp), height = heightDp.dp.coerceAtLeast(16.dp)),
    ) {
        when (shape) {
            FfiCursorShape.DEFAULT, FfiCursorShape.HIDDEN -> {
                Canvas(modifier = Modifier.fillMaxSize()) {
                    val w = size.width
                    val h = size.height
                    val arrowPath = Path().apply {
                        moveTo(0f, 0f)
                        lineTo(0f, h * 0.88f)
                        lineTo(w * 0.28f, h * 0.67f)
                        lineTo(w * 0.47f, h * 0.98f)
                        lineTo(w * 0.65f, h * 0.90f)
                        lineTo(w * 0.46f, h * 0.59f)
                        lineTo(w * 0.88f, h * 0.57f)
                        close()
                    }
                    drawPath(path = arrowPath, color = CURSOR_FILL_COLOR, style = Fill)
                    drawPath(
                        path = arrowPath,
                        color = CURSOR_STROKE_COLOR,
                        style = Stroke(
                            width = (h * 0.095f).coerceIn(1.8f, 3.4f),
                            cap = StrokeCap.Round,
                            join = StrokeJoin.Round,
                        ),
                    )
                    if (anyPressed) {
                        val r = (h * 0.16f).coerceIn(2.5f, 5f)
                        val c = Offset(w * 0.92f, h * 0.12f)
                        drawCircle(color = CURSOR_FILL_COLOR, radius = r + 1.6f, center = c)
                        drawCircle(color = tokens.accentPrimary, radius = r, center = c)
                        drawCircle(color = CURSOR_STROKE_COLOR, radius = r, center = c, style = Stroke(width = 1.5f))
                    }
                }
            }

            else -> {
                val icon = cursorIconFor(shape)
                val rotation = cursorRotationFor(shape)
                Box(
                    modifier = Modifier
                        .requiredSize(badgeSize)
                        .graphicsLayer { rotationZ = rotation }
                        .inkSurface(
                            fill = CURSOR_FILL_COLOR,
                            borderColor = CURSOR_STROKE_COLOR,
                            borderWidth = 2.dp,
                            radius = 10.dp,
                            seed = shape.ordinal + 3,
                            wobble = 0.7.dp,
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    InkIcon(
                        icon = icon,
                        contentDescription = null,
                        tint = CURSOR_STROKE_COLOR,
                        size = badgeSize * 0.58f,
                    )
                }
            }
        }

        if (middlePressed) {
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .size(19.dp)
                    .inkSurface(
                        fill = tokens.accentPrimary,
                        borderColor = tokens.textPrimary,
                        borderWidth = 1.6.dp,
                        radius = 10.dp,
                        seed = 9,
                        wobble = 0.5.dp,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                InkIcon(
                    icon = LucideIcons.Mouse,
                    contentDescription = "中键按下",
                    tint = tokens.accentForeground,
                    size = 11.dp,
                )
            }
        }
    }
}

private fun cursorIconFor(shape: FfiCursorShape): ImageVector = when (shape) {
    FfiCursorShape.POINTER -> LucideIcons.Hand
    FfiCursorShape.TEXT -> LucideIcons.Type
    FfiCursorShape.MOVE -> LucideIcons.Move
    FfiCursorShape.CROSSHAIR -> LucideIcons.Crosshair
    FfiCursorShape.NS_RESIZE, FfiCursorShape.EW_RESIZE -> LucideIcons.ArrowUpDown
    FfiCursorShape.NWSE_RESIZE, FfiCursorShape.NESW_RESIZE -> LucideIcons.Scaling
    else -> LucideIcons.MousePointer2
}

private fun cursorRotationFor(shape: FfiCursorShape): Float = when (shape) {
    FfiCursorShape.EW_RESIZE -> 90f
    FfiCursorShape.NESW_RESIZE -> 90f
    else -> 0f
}

private val CURSOR_FILL_COLOR = Color(0xFFFCFBF9)
private val CURSOR_STROKE_COLOR = Color(0xFF0A0A0A)
