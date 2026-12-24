package com.bugyuan64.telekin.ui.session

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.core.RemoteCursorAsset
import com.bugyuan64.telekin.input.CursorDisplayGeometry
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import uniffi.telekin_core.FfiCursorShape

/**
 * 远端鼠标指针：优先按主机下发的真实光标位图绘制，样式、大小与热点和电脑完全一致；
 * 位图缺失（旧主机或无法还原的异或光标）时退回内置矢量光标，并保留中键按下的亮蓝徽标反馈。
 */
@Composable
fun VirtualCursorIndicator(
    shape: FfiCursorShape,
    pressedButtons: Set<PointerButton>,
    geometry: CursorDisplayGeometry,
    asset: RemoteCursorAsset?,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val middlePressed = PointerButton.MIDDLE in pressedButtons
    val anyPressed = pressedButtons.isNotEmpty()
    val widthDp = geometry.widthDp.coerceAtLeast(MIN_CURSOR_DP)
    val heightDp = geometry.heightDp.coerceAtLeast(MIN_CURSOR_DP)

    Box(modifier = modifier.size(width = widthDp.dp, height = heightDp.dp)) {
        if (asset != null) {
            Image(
                bitmap = asset.image,
                contentDescription = null,
                contentScale = ContentScale.Fit,
                filterQuality = FilterQuality.Medium,
                modifier = Modifier.fillMaxSize(),
            )
        } else {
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
                        width = (h * 0.095f).coerceIn(1.2f, 3.0f),
                        cap = StrokeCap.Round,
                        join = StrokeJoin.Round,
                    ),
                )
            }
        }

        // 非箭头形状且没有位图时，在右下角贴一枚小徽标提示形状，不再用放大卡片替换光标本体。
        if (asset == null && shape != FfiCursorShape.DEFAULT && shape != FfiCursorShape.HIDDEN) {
            Box(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .size(SHAPE_CHIP_DP.dp)
                    .inkSurface(
                        fill = CURSOR_FILL_COLOR,
                        borderColor = CURSOR_STROKE_COLOR,
                        borderWidth = 1.dp,
                        radius = 5.dp,
                        seed = shape.ordinal + 3,
                        wobble = 0.4.dp,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                InkIcon(
                    icon = cursorIconFor(shape),
                    contentDescription = null,
                    tint = CURSOR_STROKE_COLOR,
                    size = (SHAPE_CHIP_DP * 0.68f).dp,
                )
            }
        }

        if (anyPressed) {
            Canvas(modifier = Modifier.fillMaxSize()) {
                val r = (size.height * 0.14f).coerceIn(2f, 4.5f)
                val c = Offset(size.width * 0.92f, size.height * 0.12f)
                drawCircle(color = CURSOR_FILL_COLOR, radius = r + 1.4f, center = c)
                drawCircle(color = tokens.accentPrimary, radius = r, center = c)
                drawCircle(color = CURSOR_STROKE_COLOR, radius = r, center = c, style = Stroke(width = 1.2f))
            }
        }

        if (middlePressed) {
            Box(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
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

private const val MIN_CURSOR_DP = 6f
private const val SHAPE_CHIP_DP = 14f

private fun cursorIconFor(shape: FfiCursorShape): ImageVector = when (shape) {
    FfiCursorShape.POINTER -> LucideIcons.Hand
    FfiCursorShape.TEXT -> LucideIcons.Type
    FfiCursorShape.MOVE -> LucideIcons.Move
    FfiCursorShape.CROSSHAIR -> LucideIcons.Crosshair
    FfiCursorShape.NS_RESIZE -> LucideIcons.ArrowUpDown
    FfiCursorShape.EW_RESIZE -> LucideIcons.ArrowLeftRight
    FfiCursorShape.NWSE_RESIZE, FfiCursorShape.NESW_RESIZE -> LucideIcons.Scaling
    else -> LucideIcons.MousePointer2
}

private val CURSOR_FILL_COLOR = Color(0xFFFCFBF9)
private val CURSOR_STROKE_COLOR = Color(0xFF0A0A0A)
