package com.bugyuan64.telekin.ui.theme

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlin.math.min
import kotlin.math.sin

/**
 * 手绘墨线极简风组件与修饰符。
 *
 * 视觉规则：纸面 #FCFBF9 / 墨线 #0A0A0A / 唯一强调亮蓝 #1E90FF；
 * 边框使用轻微抖动的不规则粗墨线，扁平无阴影；动效只做位移、缩放、描边与透明度，
 * 并自动遵循系统动画时长缩放（减少动态效果）。
 */

/** 米白纸面上的稀疏墨点纹理（扁平，无渐变）。 */
fun Modifier.paperDots(
    color: Color,
    spacing: Dp = 24.dp,
    dotRadius: Dp = 0.75.dp,
    alpha: Float = 0.07f,
): Modifier = drawBehind {
    val step = spacing.toPx()
    if (step <= 0f) return@drawBehind
    val radius = dotRadius.toPx()
    val c = color.copy(alpha = alpha)
    var y = step * 0.5f
    while (y < size.height) {
        var x = step * 0.5f
        while (x < size.width) {
            drawCircle(c, radius, Offset(x, y))
            x += step
        }
        y += step
    }
}

/** 构造轻微抖动、粗细随机的圆角矩形墨线路径。 */
private fun roughRoundedRectPath(
    width: Float,
    height: Float,
    radius: Float,
    seed: Int,
    wobble: Float,
): Path {
    val w = width.coerceAtLeast(4f)
    val h = height.coerceAtLeast(4f)
    val r = radius.coerceIn(2f, min(w, h) / 2f)
    val p = Path()
    fun j(i: Int): Float = sin(seed * 1.37f + i * 2.17f)
    fun n(i: Int): Float = j(i) * wobble
    val rTL = (r * (1f + 0.055f * j(71))).coerceAtLeast(2f)
    val rTR = (r * (1f + 0.055f * j(72))).coerceAtLeast(2f)
    val rBR = (r * (1f + 0.055f * j(73))).coerceAtLeast(2f)
    val rBL = (r * (1f + 0.055f * j(74))).coerceAtLeast(2f)

    p.moveTo(rTL, n(1))
    p.quadraticBezierTo(w * 0.5f, -wobble * 0.55f + n(2), w - rTR, n(3))
    p.quadraticBezierTo(w + n(4), n(5), w + n(6), rTR)
    p.quadraticBezierTo(w + wobble * 0.6f + n(7), h * 0.5f, w + n(8), h - rBR)
    p.quadraticBezierTo(w + n(9), h + n(10), w - rBR, h + n(11))
    p.quadraticBezierTo(w * 0.5f, h + wobble * 0.55f + n(12), rBL, h + n(13))
    p.quadraticBezierTo(n(14), h + n(15), n(16), h - rBL)
    p.quadraticBezierTo(-wobble * 0.6f + n(17), h * 0.5f, n(18), rTL)
    p.quadraticBezierTo(n(19), n(20), rTL, n(1))
    p.close()
    return p
}

/** 给任意组件背景绘制手绘墨线填充与边框（不裁剪子内容）。 */
fun Modifier.inkSurface(
    fill: Color,
    borderColor: Color = Color.Unspecified,
    borderWidth: Dp = 2.2.dp,
    radius: Dp = 20.dp,
    seed: Int = 0,
    wobble: Dp = 1.1.dp,
): Modifier {
    val actualBorder = if (borderColor == Color.Unspecified) {
        Color.Transparent
    } else {
        borderColor
    }
    return this.drawWithCache {
        val bw = borderWidth.toPx()
        val wobblePx = wobble.toPx()
        val margin = bw * 0.5f + wobblePx * 1.15f
        val path = roughRoundedRectPath(
            width = (size.width - margin * 2f).coerceAtLeast(4f),
            height = (size.height - margin * 2f).coerceAtLeast(4f),
            radius = radius.toPx(),
            seed = seed,
            wobble = wobblePx,
        )
        val stroke = Stroke(width = bw, cap = StrokeCap.Round, join = StrokeJoin.Round)
        onDrawBehind {
            translate(margin, margin) {
                drawPath(path, fill)
                if (actualBorder != Color.Transparent) {
                    drawPath(path, actualBorder, style = stroke)
                }
            }
        }
    }
}

/** 手绘墨线卡片：纸面填充 + 不规则粗墨线边框，可选点击与 0.985 按压回弹。 */
@Composable
fun InkCard(
    modifier: Modifier = Modifier,
    seed: Int = 0,
    color: Color = MaterialTheme.colorScheme.surface,
    radius: Dp = 22.dp,
    borderColor: Color = MaterialTheme.colorScheme.onSurface,
    borderWidth: Dp = 2.2.dp,
    contentPadding: PaddingValues = PaddingValues(18.dp),
    onClick: (() -> Unit)? = null,
    enabled: Boolean = true,
    verticalArrangement: Arrangement.Vertical = Arrangement.Top,
    content: @Composable ColumnScope.() -> Unit,
) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed && onClick != null) 0.985f else 1f,
        animationSpec = tween(durationMillis = 120, easing = FastOutSlowInEasing),
        label = "ink-card-press",
    )
    var boxModifier = modifier
        .graphicsLayer {
            scaleX = scale
            scaleY = scale
            alpha = if (enabled) 1f else 0.45f
        }
        .inkSurface(fill = color, borderColor = borderColor, borderWidth = borderWidth, radius = radius, seed = seed)
    if (onClick != null) {
        boxModifier = boxModifier.clickable(
            interactionSource = interaction,
            indication = null,
            enabled = enabled,
            role = Role.Button,
            onClick = onClick,
        )
    }
    Column(
        modifier = boxModifier.padding(contentPadding),
        verticalArrangement = verticalArrangement,
        content = content,
    )
}

enum class InkButtonStyle {
    Primary,
    Secondary,
    Ghost,
}

/** 手绘墨线按钮：主按钮亮蓝填充 + 墨线描边，按下轻微缩回。 */
@Composable
fun InkButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    enabled: Boolean = true,
    style: InkButtonStyle = InkButtonStyle.Primary,
    seed: Int = 1,
) {
    val tokens = TelekinTheme.tokens
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed && enabled) 0.96f else 1f,
        animationSpec = tween(durationMillis = 110, easing = FastOutSlowInEasing),
        label = "ink-button-press",
    )
    val fill = when (style) {
        InkButtonStyle.Primary -> tokens.accentPrimary
        InkButtonStyle.Secondary -> tokens.surface
        InkButtonStyle.Ghost -> Color.Transparent
    }
    val contentColor = if (style == InkButtonStyle.Primary) tokens.accentForeground else tokens.textPrimary
    val border = if (style == InkButtonStyle.Ghost) Color.Transparent else tokens.textPrimary
    var boxModifier = modifier
        .heightIn(min = 46.dp)
        .graphicsLayer {
            scaleX = scale
            scaleY = scale
            alpha = if (enabled) 1f else 0.42f
        }
    if (style != InkButtonStyle.Ghost) {
        boxModifier = boxModifier.inkSurface(
            fill = fill,
            borderColor = border,
            borderWidth = 2.2.dp,
            radius = 16.dp,
            seed = seed,
        )
    }
    boxModifier = boxModifier
        .clickable(
            interactionSource = interaction,
            indication = null,
            enabled = enabled,
            role = Role.Button,
            onClick = onClick,
        )
    Box(modifier = boxModifier, contentAlignment = Alignment.Center) {
        Row(
            modifier = Modifier.padding(horizontal = 18.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            if (icon != null) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                    tint = contentColor,
                )
                Spacer(modifier = Modifier.width(7.dp))
            }
            Text(
                text = text,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.Bold,
                color = contentColor,
                maxLines = 1,
            )
        }
    }
}

/** 手绘墨线图标按钮，可带圆形墨线边框。 */
@Composable
fun InkIconButton(
    icon: ImageVector,
    contentDescription: String?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    tint: Color = MaterialTheme.colorScheme.onSurface,
    size: Dp = 42.dp,
    bordered: Boolean = false,
    enabled: Boolean = true,
) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed && enabled) 0.9f else 1f,
        animationSpec = tween(durationMillis = 110, easing = FastOutSlowInEasing),
        label = "ink-icon-button-press",
    )
    var boxModifier = modifier
        .size(size)
        .graphicsLayer {
            scaleX = scale
            scaleY = scale
            alpha = if (enabled) 1f else 0.4f
        }
    if (bordered) {
        boxModifier = boxModifier.inkSurface(
            fill = MaterialTheme.colorScheme.surface,
            borderColor = MaterialTheme.colorScheme.onSurface,
            borderWidth = 2.dp,
            radius = size / 2,
            seed = 3,
            wobble = 0.8.dp,
        )
    }
    boxModifier = boxModifier.clickable(
        interactionSource = interaction,
        indication = null,
        enabled = enabled,
        role = Role.Button,
        onClick = onClick,
    )
    Box(modifier = boxModifier, contentAlignment = Alignment.Center) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            modifier = Modifier.size(size * 0.48f),
            tint = tint,
        )
    }
}

/** 手绘墨线开关：未选中为透明纸面，选中亮蓝填充，滑块 170ms 弹性滑动。 */
@Composable
fun InkSwitch(
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val tokens = TelekinTheme.tokens
    val thumbOffset by animateDpAsState(
        targetValue = if (checked) 28.dp else 4.dp,
        animationSpec = tween(durationMillis = 170, easing = FastOutSlowInEasing),
        label = "ink-switch-thumb",
    )
    val trackColor by animateColorAsState(
        targetValue = if (checked) tokens.accentPrimary else Color.Transparent,
        animationSpec = tween(durationMillis = 160),
        label = "ink-switch-track",
    )
    val interaction = remember { MutableInteractionSource() }
    Box(
        modifier = modifier
            .size(width = 54.dp, height = 30.dp)
            .graphicsLayer { alpha = if (enabled) 1f else 0.45f }
            .toggleable(
                value = checked,
                interactionSource = interaction,
                indication = null,
                enabled = enabled,
                role = Role.Switch,
                onValueChange = onCheckedChange,
            ),
        contentAlignment = Alignment.CenterStart,
    ) {
        Canvas(modifier = Modifier.matchParentSize()) {
            val bw = 2.2.dp.toPx()
            val margin = bw * 0.5f + 1.4.dp.toPx()
            val path = roughRoundedRectPath(
                width = size.width - margin * 2f,
                height = size.height - margin * 2f,
                radius = (size.height / 2f) - margin,
                seed = 9,
                wobble = 0.7.dp.toPx(),
            )
            translate(margin, margin) {
                drawPath(path, trackColor)
                drawPath(
                    path,
                    tokens.textPrimary,
                    style = Stroke(width = bw, cap = StrokeCap.Round, join = StrokeJoin.Round),
                )
            }
        }
        Box(
            modifier = Modifier
                .offset(x = thumbOffset, y = 4.dp)
                .size(22.dp)
                .drawBehind {
                    drawCircle(tokens.surface)
                    drawCircle(tokens.textPrimary, style = Stroke(width = 2.dp.toPx()))
                },
        )
    }
}

/** 手绘波浪分隔线。 */
@Composable
fun InkDivider(
    modifier: Modifier = Modifier,
    color: Color = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.28f),
) {
    Canvas(modifier = modifier.fillMaxWidth().height(7.dp)) {
        val cy = size.height * 0.5f
        val amp = size.height * 0.2f
        val step = 14.dp.toPx().coerceAtLeast(4f)
        val path = Path()
        path.moveTo(0f, cy)
        var x = 0f
        var i = 0
        while (x <= size.width) {
            path.lineTo(x, cy + sin(i * 1.9f) * amp)
            x += step
            i++
        }
        drawPath(
            path = path,
            color = color,
            style = Stroke(width = 1.5.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
    }
}

/** 逐笔描出的手绘波浪下划线（亮蓝强调）。 */
@Composable
fun SquiggleLine(
    modifier: Modifier = Modifier,
    color: Color = TelekinTheme.tokens.accentPrimary,
    strokeWidth: Dp = 2.dp,
    animate: Boolean = true,
) {
    var started by remember { mutableStateOf(!animate) }
    LaunchedEffect(Unit) {
        if (animate) {
            delay(70)
            started = true
        }
    }
    val progress by animateFloatAsState(
        targetValue = if (started) 1f else 0f,
        animationSpec = tween(durationMillis = 320, easing = FastOutSlowInEasing),
        label = "squiggle-draw",
    )
    Canvas(modifier = modifier) {
        if (progress <= 0f) return@Canvas
        val w = size.width * progress
        val cy = size.height * 0.5f
        val amp = size.height * 0.22f
        val steps = (w / 8.dp.toPx().coerceAtLeast(3f)).toInt().coerceAtLeast(2)
        val path = Path()
        path.moveTo(0f, cy)
        for (i in 1..steps) {
            val x = w * i / steps
            path.lineTo(x, cy + sin(i * 1.85f) * amp)
        }
        drawPath(
            path = path,
            color = color,
            style = Stroke(width = strokeWidth.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
    }
}

/** 手绘标题：图标 + 粗体标题 + 逐笔描出的亮蓝波浪下划线。 */
@Composable
fun InkTitle(
    text: String,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    underlineWidthFraction: Float = 0.34f,
    trailing: @Composable RowScope.() -> Unit = {},
) {
    val tokens = TelekinTheme.tokens
    Column(modifier = modifier) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (icon != null) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier.size(20.dp),
                    tint = tokens.accentPrimary,
                )
            }
            Text(
                text = text,
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.Bold,
                color = tokens.textPrimary,
            )
            Spacer(modifier = Modifier.weight(1f))
            trailing()
        }
        Spacer(modifier = Modifier.height(4.dp))
        SquiggleLine(
            modifier = Modifier
                .fillMaxWidth(underlineWidthFraction.coerceIn(0.12f, 1f))
                .height(6.dp),
            color = tokens.accentPrimary,
        )
    }
}

/** 极简墨线状态标签。 */
@Composable
fun InkBadge(
    text: String,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    accent: Boolean = false,
) {
    val tokens = TelekinTheme.tokens
    val fill = if (accent) tokens.accentPrimary else tokens.surface
    val fg = if (accent) tokens.accentForeground else tokens.textPrimary
    Row(
        modifier = modifier.inkSurface(
            fill = fill,
            borderColor = tokens.textPrimary,
            borderWidth = 1.8.dp,
            radius = 12.dp,
            seed = text.hashCode(),
            wobble = 0.7.dp,
        ).padding(horizontal = 9.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (icon != null) {
            Icon(icon, null, Modifier.size(13.dp), tint = fg)
        }
        Text(
            text = text,
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.SemiBold,
            color = fg,
            maxLines = 1,
        )
    }
}

/** 极简错峰入场：轻微上移 + 淡入，自动遵循系统动画缩放。 */
@Composable
fun InkReveal(
    index: Int = 0,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    var shown by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay((index.coerceIn(0, 8) * 45).toLong())
        shown = true
    }
    val alpha by animateFloatAsState(
        targetValue = if (shown) 1f else 0f,
        animationSpec = tween(durationMillis = 240, easing = FastOutSlowInEasing),
        label = "ink-reveal-alpha",
    )
    val offsetY by animateDpAsState(
        targetValue = if (shown) 0.dp else 10.dp,
        animationSpec = tween(durationMillis = 280, easing = FastOutSlowInEasing),
        label = "ink-reveal-offset",
    )
    Box(
        modifier = modifier.graphicsLayer {
            this.alpha = alpha
            translationY = offsetY.toPx()
        },
    ) {
        content()
    }
}

/** Lucide 线性图标快捷封装：默认 20dp、继承当前内容色。 */
@Composable
fun InkIcon(
    icon: ImageVector,
    contentDescription: String?,
    modifier: Modifier = Modifier,
    tint: Color = MaterialTheme.colorScheme.onSurface,
    size: Dp = 20.dp,
) {
    Icon(
        imageVector = icon,
        contentDescription = contentDescription,
        modifier = modifier.size(size),
        tint = tint,
    )
}
