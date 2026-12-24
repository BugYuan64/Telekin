package com.bugyuan64.telekin.ui.pairing

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Handler
import android.os.Looper
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.data.BoundHostInfo
import com.bugyuan64.telekin.ui.theme.InkButton
import com.bugyuan64.telekin.ui.theme.InkCard
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkIconButton
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import com.bugyuan64.telekin.ui.theme.paperDots
import com.google.zxing.BinaryBitmap
import com.google.zxing.LuminanceSource
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlin.math.sin

private val ScannerStageBg = Color(0xFF0C0C0C)
private val ScannerScrim = Color(0xB30A0A0A)
private val ScannerFrameColor = Color(0xFFFCFBF9)
private const val QR_ROI_FRACTION = 0.68f

/**
 * 扫码绑定页：CameraX 取景 + 手绘墨线遮罩 + 矩形二维码锁定框与扫描动效，
 * ZXing 离线识别电脑端二维码；识别后调用 `coreBridge.pairWithQr`，等待 Windows 端确认绑定。
 */
@Composable
fun PairingScreen(
    coreBridge: CoreBridge,
    onPaired: (BoundHostInfo) -> Unit,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    val mainHandler = remember { Handler(Looper.getMainLooper()) }

    var hasPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    var permissionRequested by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var pairedBinding by remember { mutableStateOf<BoundHostInfo?>(null) }
    var alreadyBound by remember { mutableStateOf(false) }
    var errorText by remember { mutableStateOf<String?>(null) }
    var camera by remember { mutableStateOf<Camera?>(null) }
    var hasFlash by remember { mutableStateOf(false) }
    var torchOn by remember { mutableStateOf(false) }

    val handled = remember { AtomicBoolean(false) }
    val busyFlag = remember { AtomicBoolean(false) }
    val analysisExecutor = remember { Executors.newSingleThreadExecutor() }
    val previewView = remember {
        PreviewView(context).apply {
            implementationMode = PreviewView.ImplementationMode.COMPATIBLE
            scaleType = PreviewView.ScaleType.FILL_CENTER
        }
    }
    var cameraProvider by remember { mutableStateOf<ProcessCameraProvider?>(null) }

    val permissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        hasPermission = granted
        permissionRequested = true
    }

    LaunchedEffect(Unit) {
        if (!hasPermission && !permissionRequested) {
            permissionLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    fun handleQr(raw: String) {
        if (!raw.startsWith("telekin://pair")) return
        if (busyFlag.get() || !handled.compareAndSet(false, true)) return
        busyFlag.set(true)
        busy = true
        alreadyBound = false
        errorText = null
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        scope.launch {
            val result = coreBridge.pairWithQr(raw)
            result.onSuccess { outcome ->
                alreadyBound = outcome.alreadyBound
                pairedBinding = outcome.binding
                scope.launch {
                    delay(if (outcome.alreadyBound) 1100 else 720)
                    onPaired(outcome.binding)
                }
            }.onFailure { err ->
                busy = false
                busyFlag.set(false)
                handled.set(false)
                errorText = err.message ?: "配对失败，请刷新电脑端二维码后重试"
            }
        }
    }

    LaunchedEffect(hasPermission, lifecycleOwner) {
        if (!hasPermission) return@LaunchedEffect
        try {
            val provider = awaitCameraProvider(context)
            cameraProvider = provider
            val preview = Preview.Builder().build().also {
                it.setSurfaceProvider(previewView.surfaceProvider)
            }
            val analysis = ImageAnalysis.Builder()
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .build()
            val analyzer = QrCodeAnalyzer(
                paused = { handled.get() || busyFlag.get() },
                onDecoded = { text -> mainHandler.post { handleQr(text) } },
            )
            analysis.setAnalyzer(analysisExecutor, analyzer)
            provider.unbindAll()
            val boundCamera = provider.bindToLifecycle(
                lifecycleOwner,
                CameraSelector.DEFAULT_BACK_CAMERA,
                preview,
                analysis,
            )
            camera = boundCamera
            hasFlash = runCatching { boundCamera.cameraInfo.hasFlashUnit() }.getOrDefault(false)
        } catch (err: Throwable) {
            errorText = "无法启动相机: ${err.message ?: "未知错误"}"
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            handled.set(true)
            coreBridge.cancelPairing()
            runCatching { cameraProvider?.unbindAll() }
            runCatching { analysisExecutor.shutdown() }
        }
    }

    val infiniteTransition = rememberInfiniteTransition(label = "qr-scanner")
    val scanProgress by infiniteTransition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1900, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "scan-beam",
    )
    val pulseAlpha by infiniteTransition.animateFloat(
        initialValue = 0.35f,
        targetValue = 0.9f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1100, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "frame-pulse",
    )

    if (!hasPermission) {
        Box(
            modifier = modifier
                .fillMaxSize()
                .background(tokens.canvas)
                .paperDots(tokens.textPrimary, alpha = if (tokens.isDark) 0.05f else 0.07f),
        ) {
            InkIconButton(
                icon = LucideIcons.X,
                contentDescription = "取消扫码",
                onClick = { coreBridge.cancelPairing(); onCancel() },
                bordered = true,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .statusBarsPadding()
                    .padding(14.dp),
            )
            InkCard(
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(horizontal = 26.dp)
                    .fillMaxWidth(),
                seed = 7,
                contentPadding = PaddingValues(horizontal = 24.dp, vertical = 26.dp),
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        InkIcon(
                            icon = LucideIcons.Camera,
                            contentDescription = null,
                            tint = tokens.accentPrimary,
                            size = 46.dp,
                        )
                        InkIcon(
                            icon = LucideIcons.Sparkles,
                            contentDescription = null,
                            tint = tokens.textPrimary,
                            size = 18.dp,
                        )
                        InkIcon(
                            icon = LucideIcons.QrCode,
                            contentDescription = null,
                            tint = tokens.textPrimary,
                            size = 46.dp,
                        )
                    }
                    Spacer(modifier = Modifier.height(16.dp))
                    Text(
                        text = "需要相机权限",
                        style = MaterialTheme.typography.headlineSmall,
                        color = tokens.textPrimary,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(modifier = Modifier.height(8.dp))
                    Text(
                        text = "Telekin 仅使用相机识别电脑端绑定码，不会上传或保存画面。",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.textSecondary,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(modifier = Modifier.height(20.dp))
                    InkButton(
                        text = "授予相机权限",
                        onClick = { permissionLauncher.launch(Manifest.permission.CAMERA) },
                        icon = LucideIcons.Camera,
                        modifier = Modifier.fillMaxWidth(),
                        seed = 8,
                    )
                }
            }
        }
        return
    }

    val activeColor by animateColorAsState(
        targetValue = when {
            busy || pairedBinding != null -> tokens.accentPrimary
            else -> ScannerFrameColor
        },
        animationSpec = tween(durationMillis = 180, easing = FastOutSlowInEasing),
        label = "qr-frame-color",
    )

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(ScannerStageBg),
    ) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { previewView },
        )

        QrScannerOverlay(
            activeColor = activeColor,
            showBeam = pairedBinding == null && !busy && errorText == null,
            scanProgress = scanProgress,
            pulseAlpha = pulseAlpha,
            errorPulse = errorText != null,
        )

        // 顶部纸面墨线悬浮栏
        Box(
            modifier = Modifier
                .align(Alignment.TopCenter)
                .statusBarsPadding()
                .padding(horizontal = 14.dp, vertical = 10.dp)
                .fillMaxWidth()
                .inkSurface(
                    fill = tokens.surface,
                    borderColor = tokens.textPrimary,
                    borderWidth = 2.4.dp,
                    radius = 22.dp,
                    seed = 12,
                )
                .padding(horizontal = 6.dp, vertical = 6.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                InkIconButton(
                    icon = LucideIcons.X,
                    contentDescription = "取消扫码",
                    onClick = { coreBridge.cancelPairing(); onCancel() },
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "扫描电脑上的二维码",
                        style = MaterialTheme.typography.headlineSmall.copy(fontSize = 21.sp, lineHeight = 26.sp),
                        color = tokens.textPrimary,
                        maxLines = 1,
                    )
                    Text(
                        text = "Telekin 设备绑定",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.textSecondary,
                    )
                }
                if (hasFlash) {
                    InkIconButton(
                        icon = if (torchOn) LucideIcons.Flashlight else LucideIcons.FlashlightOff,
                        contentDescription = if (torchOn) "关闭闪光灯" else "打开闪光灯",
                        onClick = {
                            val next = !torchOn
                            torchOn = next
                            runCatching { camera?.cameraControl?.enableTorch(next) }
                        },
                        tint = if (torchOn) tokens.accentPrimary else tokens.textPrimary,
                        bordered = true,
                    )
                } else {
                    Spacer(modifier = Modifier.size(46.dp))
                }
            }
        }

        // 识别成功、等待电脑确认、绑定成功的中央实时反馈
        if (busy || pairedBinding != null) {
            Box(
                modifier = Modifier
                    .align(Alignment.Center)
                    .inkSurface(
                        fill = tokens.surface,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.6.dp,
                        radius = 24.dp,
                        seed = 21,
                    )
                    .padding(horizontal = 26.dp, vertical = 22.dp),
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    if (pairedBinding != null) {
                        PairingSuccessMark()
                    } else {
                        CircularProgressIndicator(
                            modifier = Modifier.size(34.dp),
                            strokeWidth = 2.8.dp,
                            color = tokens.accentPrimary,
                            trackColor = tokens.textPrimary.copy(alpha = 0.12f),
                        )
                    }
                    Spacer(modifier = Modifier.height(12.dp))
                    Text(
                        text = when {
                            alreadyBound -> "该设备已绑定"
                            pairedBinding != null -> "绑定成功"
                            else -> "已识别二维码"
                        },
                        style = MaterialTheme.typography.headlineSmall,
                        color = tokens.textPrimary,
                    )
                    Spacer(modifier = Modifier.height(3.dp))
                    Text(
                        text = when {
                            alreadyBound -> "本机已保存该电脑的绑定信息，无需重复绑定"
                            pairedBinding != null -> "正在进入远程桌面主页面…"
                            else -> "等待电脑端确认…"
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.textSecondary,
                    )
                }
            }
        }

        // 底部纸面墨线状态/错误提示卡
        Box(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
                .padding(horizontal = 14.dp, vertical = 18.dp)
                .fillMaxWidth()
                .inkSurface(
                    fill = tokens.surface,
                    borderColor = tokens.textPrimary,
                    borderWidth = if (errorText != null) 2.8.dp else 2.4.dp,
                    radius = 22.dp,
                    seed = 31,
                )
                .padding(horizontal = 18.dp, vertical = 16.dp),
        ) {
            when {
                busy -> Row(verticalAlignment = Alignment.CenterVertically) {
                    InkIcon(
                        icon = if (pairedBinding != null) LucideIcons.Check else LucideIcons.ScanLine,
                        contentDescription = null,
                        tint = tokens.accentPrimary,
                        size = 22.dp,
                    )
                    Spacer(modifier = Modifier.width(10.dp))
                    Column {
                        Text(
                            text = when {
                                alreadyBound -> "该设备已绑定"
                                pairedBinding != null -> "绑定成功"
                                else -> "已识别电脑端二维码"
                            },
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.textPrimary,
                        )
                        Spacer(modifier = Modifier.height(2.dp))
                        Text(
                            text = when {
                                alreadyBound -> "该电脑已在本机绑定列表中，正在进入主页面…"
                                pairedBinding != null -> "已保存本机绑定信息，正在进入主页面…"
                                else -> "请在电脑弹窗中点击「允许本次」或「始终信任」完成绑定"
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.textSecondary,
                        )
                    }
                }

                errorText != null -> Column {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        InkIcon(
                            icon = LucideIcons.CircleExclamationPoint,
                            contentDescription = null,
                            tint = tokens.accentPrimary,
                            size = 22.dp,
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = "配对未完成",
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.textPrimary,
                        )
                    }
                    Spacer(modifier = Modifier.height(6.dp))
                    Text(
                        text = errorText.orEmpty(),
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.textSecondary,
                    )
                    Spacer(modifier = Modifier.height(12.dp))
                    InkButton(
                        text = "重新扫描",
                        onClick = {
                            errorText = null
                            busy = false
                            busyFlag.set(false)
                            handled.set(false)
                        },
                        icon = LucideIcons.RefreshCw,
                        seed = 33,
                    )
                }

                else -> Row(verticalAlignment = Alignment.CenterVertically) {
                    InkIcon(
                        icon = LucideIcons.ScanLine,
                        contentDescription = null,
                        tint = tokens.accentPrimary.copy(alpha = 0.55f + 0.45f * pulseAlpha),
                        size = 22.dp,
                    )
                    Spacer(modifier = Modifier.width(10.dp))
                    Column {
                        Text(
                            text = "将电脑上的二维码放入取景框内",
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.textPrimary,
                        )
                        Spacer(modifier = Modifier.height(2.dp))
                        Text(
                            text = "识别后请在电脑上确认；二维码会自动识别，无需按快门",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.textSecondary,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PairingSuccessMark() {
    val tokens = TelekinTheme.tokens
    var started by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { started = true }
    val progress by animateFloatAsState(
        targetValue = if (started) 1f else 0f,
        animationSpec = tween(durationMillis = 420, easing = FastOutSlowInEasing),
        label = "pair-success-check",
    )
    Canvas(
        modifier = Modifier
            .size(48.dp)
            .graphicsLayer {
                val scale = 0.9f + 0.1f * progress
                scaleX = scale
                scaleY = scale
            },
    ) {
        val strokeWidth = 2.6.dp.toPx()
        drawCircle(color = tokens.accentPrimary.copy(alpha = 0.94f))
        drawCircle(
            color = tokens.textPrimary,
            style = Stroke(width = strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
        val p1 = Offset(size.width * 0.27f, size.height * 0.53f)
        val p2 = Offset(size.width * 0.43f, size.height * 0.69f)
        val p3 = Offset(size.width * 0.74f, size.height * 0.34f)
        val first = (progress / 0.45f).coerceIn(0f, 1f)
        val second = ((progress - 0.45f) / 0.55f).coerceIn(0f, 1f)
        fun lerp(a: Offset, b: Offset, t: Float) = Offset(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
        val checkWidth = 3.dp.toPx()
        if (first > 0f) {
            val end = lerp(p1, p2, first)
            drawLine(tokens.textPrimary, p1, end, strokeWidth = checkWidth, cap = StrokeCap.Round)
        }
        if (second > 0f) {
            val end = lerp(p2, p3, second)
            drawLine(tokens.textPrimary, p2, end, strokeWidth = checkWidth, cap = StrokeCap.Round)
        }
    }
}

/** 全屏遮罩 + 手绘墨线矩形二维码锁定框（抖动四角括号、墨线圆角边框与亮蓝扫描线）。 */
@Composable
private fun QrScannerOverlay(
    activeColor: Color,
    showBeam: Boolean,
    scanProgress: Float,
    pulseAlpha: Float,
    errorPulse: Boolean,
) {
    Canvas(modifier = Modifier.fillMaxSize()) {
        val side = minOf(size.minDimension * QR_ROI_FRACTION, 300.dp.toPx())
        val left = (size.width - side) / 2f
        val top = (size.height - side) / 2f
        val radius = 22.dp.toPx()
        val corner = CornerRadius(radius, radius)
        val frame = Rect(left, top, left + side, top + side)

        // 外围压暗遮罩，中间挖出矩形取景窗口。
        val scrim = Path().apply {
            fillType = PathFillType.EvenOdd
            addRect(Rect(0f, 0f, size.width, size.height))
            addRoundRect(RoundRect(left, top, left + side, top + side, corner))
        }
        drawPath(scrim, color = ScannerScrim)

        // 手绘墨线取景框：轻微抖动 + 粗细变化。
        val jitter = if (errorPulse) 2.2f else 1.2f
        val wobble = sin(scanProgress * 6.28318f) * jitter
        val roughFrame = Path().apply {
            moveTo(left + radius, top + wobble * 0.6f)
            quadraticBezierTo(left + side * 0.5f, top - wobble, left + side - radius, top + wobble * 0.4f)
            quadraticBezierTo(left + side + wobble, top + wobble * 0.3f, left + side + wobble * 0.5f, top + radius)
            quadraticBezierTo(left + side + wobble, top + side * 0.5f, left + side - wobble * 0.4f, top + side - radius)
            quadraticBezierTo(left + side + wobble * 0.3f, top + side + wobble * 0.5f, left + side - radius, top + side + wobble * 0.4f)
            quadraticBezierTo(left + side * 0.5f, top + side + wobble, left + radius, top + side - wobble * 0.3f)
            quadraticBezierTo(left - wobble, top + side - wobble * 0.3f, left - wobble * 0.4f, top + side - radius)
            quadraticBezierTo(left - wobble * 0.8f, top + side * 0.5f, left + wobble * 0.4f, top + radius)
            quadraticBezierTo(left - wobble * 0.2f, top - wobble * 0.4f, left + radius, top + wobble * 0.6f)
            close()
        }
        drawPath(
            path = roughFrame,
            color = ScannerFrameColor.copy(alpha = 0.35f),
            style = Stroke(width = 1.6.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round),
        )

        // 四角粗墨线手绘锁定括号（两遍微偏移模拟马克笔笔触）。
        val bracket = 26.dp.toPx()
        val pulseWidth = if (errorPulse) 1.2f else (0.35f + 0.65f * pulseAlpha)
        val strokeWidth = (if (errorPulse) 5.2.dp.toPx() else 4.2.dp.toPx())
        val bracketStyle = Stroke(width = strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round)

        fun DrawScope.drawBracket(
            cornerX: Float,
            cornerY: Float,
            dx: Float,
            dy: Float,
            seed: Float,
        ) {
            val wob = sin(scanProgress * 6.28318f * 2f + seed) * 1.6f
            val p = Path().apply {
                moveTo(cornerX + dx * radius, cornerY + wob * 0.5f)
                quadraticBezierTo(
                    cornerX + dx * radius * 0.45f,
                    cornerY + dy * radius * 0.45f,
                    cornerX + wob * 0.4f,
                    cornerY + dy * radius,
                )
            }
            drawPath(p, activeColor, style = bracketStyle)
            drawPath(
                p,
                activeColor.copy(alpha = 0.32f * pulseWidth),
                style = Stroke(width = strokeWidth * 1.85f, cap = StrokeCap.Round),
            )
            drawLine(
                color = activeColor,
                start = Offset(cornerX, cornerY + dy * (radius + 4.dp.toPx() * dy)),
                end = Offset(cornerX + wob * 0.3f, cornerY + dy * (radius + bracket)) + Offset(dx * wob * 0.2f, 0f),
                strokeWidth = strokeWidth,
                cap = StrokeCap.Round,
            )
            drawLine(
                color = activeColor,
                start = Offset(cornerX + dx * (radius + 4.dp.toPx() * dx), cornerY),
                end = Offset(cornerX + dx * (radius + bracket), cornerY + wob * 0.3f) + Offset(0f, dy * wob * 0.2f),
                strokeWidth = strokeWidth,
                cap = StrokeCap.Round,
            )
        }

        drawBracket(left, top, 1f, 1f, 0f)
        drawBracket(left + side, top, -1f, 1f, 1.7f)
        drawBracket(left + side, top + side, -1f, -1f, 3.1f)
        drawBracket(left, top + side, 1f, -1f, 4.9f)

        if (showBeam) {
            val clip = Path().apply {
                addRoundRect(RoundRect(left, top, left + side, top + side, corner))
            }
            clipPath(clip) {
                val travel = side - 28.dp.toPx()
                val beamY = top + 14.dp.toPx() + travel * scanProgress
                val beamLeft = left + 12.dp.toPx()
                val beamRight = left + side - 12.dp.toPx()
                val sweep = sin(scanProgress * 6.28318f) * 3f

                // 无渐变的浅色扫描带 + 手绘亮蓝墨线。
                drawRect(
                    color = Color(0x141E90FF),
                    topLeft = Offset(left, beamY - 10.dp.toPx()),
                    size = Size(side, 20.dp.toPx()),
                )
                val beam = Path().apply {
                    moveTo(beamLeft, beamY + sweep * 0.4f)
                    quadraticBezierTo(
                        (beamLeft + beamRight) / 2f,
                        beamY - 1.8.dp.toPx() + sweep,
                        beamRight,
                        beamY - sweep * 0.4f,
                    )
                }
                drawPath(
                    path = beam,
                    color = activeColor.copy(alpha = 0.94f),
                    style = Stroke(width = 2.4.dp.toPx(), cap = StrokeCap.Round),
                )
            }
        }
    }
}

private suspend fun awaitCameraProvider(context: Context): ProcessCameraProvider =
    suspendCancellableCoroutine { continuation ->
        val future = ProcessCameraProvider.getInstance(context)
        future.addListener(
            {
                if (!continuation.isActive) return@addListener
                runCatching { future.get() }
                    .onSuccess { continuation.resume(it) }
                    .onFailure { continuation.resumeWithException(it) }
            },
            ContextCompat.getMainExecutor(context),
        )
    }

/**
 * 只分析屏幕中央与取景框对应的方形 ROI（60fps 预览下也能低延迟识别），
 * 支持任意方向二维码；配对失败后 `paused` 解除即可继续扫描，不再永久停止。
 */
private class QrCodeAnalyzer(
    private val paused: () -> Boolean,
    private val onDecoded: (String) -> Unit,
) : ImageAnalysis.Analyzer {
    private val reader = QRCodeReader()
    private val lastAttemptMs = AtomicLong(0L)

    override fun analyze(image: ImageProxy) {
        try {
            if (paused()) return
            val now = System.currentTimeMillis()
            if (now - lastAttemptMs.get() < 220L) return
            lastAttemptMs.set(now)
            val mediaImage = image.image ?: return
            val width = mediaImage.width
            val height = mediaImage.height
            if (width <= 0 || height <= 0) return
            val plane = image.planes[0]
            val buffer = plane.buffer.duplicate()
            val rowStride = plane.rowStride
            val yBytes = ByteArray(width * height)
            val row = ByteArray(width)
            for (r in 0 until height) {
                buffer.position(minOf(r * rowStride, buffer.limit()))
                val toRead = minOf(width, buffer.remaining())
                if (toRead <= 0) break
                buffer.get(row, 0, toRead)
                System.arraycopy(row, 0, yBytes, r * width, toRead)
            }
            val side = (minOf(width, height) * QR_ROI_FRACTION).toInt().coerceAtLeast(64)
            val cropLeft = ((width - side) / 2).coerceAtLeast(0)
            val cropTop = ((height - side) / 2).coerceAtLeast(0)
            val base: LuminanceSource = PlanarYUVLuminanceSource(
                yBytes,
                width,
                height,
                cropLeft,
                cropTop,
                side,
                side,
                false,
            )
            var source: LuminanceSource = base
            repeat(4) { attempt ->
                try {
                    val result = reader.decode(BinaryBitmap(HybridBinarizer(source)))
                    val text = result.text?.trim().orEmpty()
                    if (text.startsWith("telekin://pair")) {
                        onDecoded(text)
                        return
                    }
                } catch (_: Throwable) {
                    // 当前方向未识别，尝试旋转后的图像。
                }
                if (attempt < 3 && source.isRotateSupported) {
                    source = source.rotateCounterClockwise()
                }
            }
        } catch (_: Throwable) {
            // 单帧识别失败忽略
        } finally {
            image.close()
        }
    }
}
