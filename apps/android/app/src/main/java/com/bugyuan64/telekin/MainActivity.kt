package com.bugyuan64.telekin

import android.Manifest
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.view.KeyEvent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.input.KeyActionListener
import com.bugyuan64.telekin.input.KeyController
import com.bugyuan64.telekin.input.MouseController
import com.bugyuan64.telekin.ui.home.HomeScreen
import com.bugyuan64.telekin.ui.pairing.PairingScreen
import com.bugyuan64.telekin.ui.session.MainScreen
import com.bugyuan64.telekin.ui.session.SessionScreen
import com.bugyuan64.telekin.ui.settings.SettingsScreen
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.SquiggleLine
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import com.bugyuan64.telekin.ui.theme.paperDots
import uniffi.telekin_core.FfiSessionState

private enum class MainTab(val label: String) {
    HOME("首页"),
    SETTINGS("设置"),
}

/**
 * 单 Activity 入口：首页（扫码绑定 / 已绑定电脑）→ 主页面（顶部电脑窗口）→ 全屏横屏控制。
 */
class MainActivity : ComponentActivity() {
    private val coreBridge: CoreBridge by lazy { (application as TelekinApp).coreBridge }

    private val keyController: KeyController by lazy {
        KeyController(
            object : KeyActionListener {
                override fun onKey(webCode: String, pressed: Boolean) {
                    coreBridge.sendKey(webCode, pressed)
                }

                override fun onTextCommit(text: String) {
                    coreBridge.sendText(text)
                }
            },
        )
    }

    @Volatile
    private var hardwareKeyboardActive: Boolean = false

    @Volatile
    private var suppressHardwareKeyboard: Boolean = false

    private var notificationPermissionRequested: Boolean = false

    private val notificationPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) {
            // 前台服务通知权限是否授予由系统策略决定，会话保活仍会继续运行。
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }

        setContent {
            TelekinRoot(
                coreBridge = coreBridge,
                onWindowModeChanged = { fullscreen, keepScreenOn, isDark, keepScreenBright, brightness ->
                    applyWindowMode(fullscreen, keepScreenOn, isDark, keepScreenBright, brightness)
                },
                onHardwareKeyboardStateChanged = { active, suppressed ->
                    hardwareKeyboardActive = active
                    suppressHardwareKeyboard = suppressed
                },
                onRequestSessionNotificationPermission = { maybeRequestPostNotificationsPermission() },
            )
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (hardwareKeyboardActive && !suppressHardwareKeyboard) {
            if (keyController.onKeyEvent(event)) {
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus) {
            keyController.releaseAll()
            MouseController.releaseAll()
            coreBridge.releaseAllKeys()
        }
    }

    override fun onStop() {
        keyController.releaseAll()
        MouseController.releaseAll()
        coreBridge.releaseAllKeys()
        super.onStop()
    }

    private fun maybeRequestPostNotificationsPermission() {
        if (notificationPermissionRequested) return
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
        val granted = ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        if (!granted) {
            notificationPermissionRequested = true
            notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    private fun applyWindowMode(
        inFullscreen: Boolean,
        keepScreenOn: Boolean,
        isDarkTheme: Boolean,
        keepScreenBright: Boolean,
        brightness: Float,
    ) {
        val insetsController = WindowInsetsControllerCompat(window, window.decorView)
        if (inFullscreen) {
            if (requestedOrientation != ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE) {
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            }
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            // 纯黑舞台会让系统自适应亮度持续下调；按偏好把窗口亮度提到目标值，退出全屏时还原。
            window.attributes = window.attributes.apply {
                screenBrightness = if (keepScreenBright) {
                    brightness.coerceIn(0.05f, 1.0f)
                } else {
                    WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE
                }
            }
            insetsController.systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            insetsController.hide(WindowInsetsCompat.Type.systemBars())
            insetsController.isAppearanceLightStatusBars = false
            insetsController.isAppearanceLightNavigationBars = false
        } else {
            if (requestedOrientation != ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED) {
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            }
            if (keepScreenOn) {
                window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            } else {
                window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
            window.attributes = window.attributes.apply {
                screenBrightness = WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE
            }
            insetsController.show(WindowInsetsCompat.Type.systemBars())
            insetsController.isAppearanceLightStatusBars = !isDarkTheme
            insetsController.isAppearanceLightNavigationBars = !isDarkTheme
        }
    }
}

@Composable
private fun TelekinRoot(
    coreBridge: CoreBridge,
    onWindowModeChanged: (fullscreen: Boolean, keepScreenOn: Boolean, isDark: Boolean, keepScreenBright: Boolean, brightness: Float) -> Unit,
    onHardwareKeyboardStateChanged: (active: Boolean, suppressed: Boolean) -> Unit,
    onRequestSessionNotificationPermission: () -> Unit,
) {
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val initializing by coreBridge.initializing.collectAsState()
    val activeBinding by coreBridge.activeBinding.collectAsState()
    val sessionState by coreBridge.sessionState.collectAsState()
    val frameReady by coreBridge.frameReady.collectAsState()

    var showPairing by rememberSaveable { mutableStateOf(false) }
    var fullscreenSession by rememberSaveable { mutableStateOf(false) }
    var selectedTab by rememberSaveable { mutableStateOf(MainTab.HOME) }
    var suppressHardwareKeys by rememberSaveable { mutableStateOf(false) }

    // 主动断开后保留当前绑定并停留在主页面（显示已断开与重试），只有返回首页/离开会话才清除绑定。
    val sessionRoute = activeBinding != null && (
        CoreBridge.isSessionActive(sessionState) ||
            sessionState == FfiSessionState.FAILED ||
            sessionState == FfiSessionState.CLOSED ||
            sessionState == FfiSessionState.IDLE
        )
    val inFullscreen = sessionRoute && fullscreenSession && sessionState == FfiSessionState.CONNECTED

    LaunchedEffect(activeBinding) {
        if (activeBinding == null) {
            fullscreenSession = false
        }
    }
    LaunchedEffect(sessionState) {
        if (sessionState != FfiSessionState.CONNECTED) {
            fullscreenSession = false
        }
        if (CoreBridge.isSessionActive(sessionState)) {
            onRequestSessionNotificationPermission()
        }
    }
    LaunchedEffect(inFullscreen, sessionRoute, prefs.darkTheme, prefs.keepScreenBright, prefs.screenBrightness) {
        onWindowModeChanged(
            inFullscreen,
            sessionRoute,
            prefs.darkTheme,
            prefs.keepScreenBright,
            prefs.screenBrightness,
        )
    }
    LaunchedEffect(sessionState, frameReady, suppressHardwareKeys) {
        onHardwareKeyboardStateChanged(sessionState == FfiSessionState.CONNECTED && frameReady, suppressHardwareKeys)
    }

    TelekinTheme(darkTheme = prefs.darkTheme) {
        val tokens = TelekinTheme.tokens
        Surface(
            modifier = Modifier.fillMaxSize(),
            color = tokens.canvas,
            contentColor = tokens.textPrimary,
        ) {
            when {
                initializing -> SplashView()

                showPairing -> {
                    BackHandler { showPairing = false }
                    PairingScreen(
                        coreBridge = coreBridge,
                        onPaired = { showPairing = false },
                        onCancel = { showPairing = false },
                    )
                }

                inFullscreen -> {
                    SessionScreen(
                        coreBridge = coreBridge,
                        onExitFullscreen = { fullscreenSession = false },
                        onSuppressHardwareKeyboardChanged = { suppressed ->
                            suppressHardwareKeys = suppressed
                        },
                    )
                }

                sessionRoute -> {
                    MainScreen(
                        coreBridge = coreBridge,
                        onEnterFullscreen = {
                            if (sessionState == FfiSessionState.CONNECTED) {
                                fullscreenSession = true
                            }
                        },
                        onBackHome = { fullscreenSession = false },
                    )
                }

                else -> {
                    Scaffold(
                        containerColor = tokens.canvas,
                        bottomBar = {
                            InkBottomBar(
                                selectedTab = selectedTab,
                                onSelect = { selectedTab = it },
                            )
                        },
                    ) { innerPadding ->
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(innerPadding),
                        ) {
                            when (selectedTab) {
                                MainTab.HOME -> HomeScreen(
                                    coreBridge = coreBridge,
                                    onScanQr = { showPairing = true },
                                    onEnterBinding = { binding -> coreBridge.connectToBinding(binding) },
                                )
                                MainTab.SETTINGS -> SettingsScreen(coreBridge = coreBridge)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun InkBottomBar(
    selectedTab: MainTab,
    onSelect: (MainTab) -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.surface)
            .navigationBarsPadding(),
    ) {
        SquiggleLine(
            modifier = Modifier
                .fillMaxWidth()
                .height(7.dp)
                .padding(horizontal = 16.dp),
            color = tokens.textPrimary.copy(alpha = 0.72f),
            strokeWidth = 1.8.dp,
            animate = false,
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            InkTabItem(
                label = MainTab.HOME.label,
                selected = selectedTab == MainTab.HOME,
                icon = LucideIcons.MonitorSmartphone,
                onClick = { onSelect(MainTab.HOME) },
                modifier = Modifier.weight(1f),
            )
            InkTabItem(
                label = MainTab.SETTINGS.label,
                selected = selectedTab == MainTab.SETTINGS,
                icon = LucideIcons.Settings,
                onClick = { onSelect(MainTab.SETTINGS) },
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun InkTabItem(
    label: String,
    selected: Boolean,
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val tint by animateColorAsState(
        targetValue = if (selected) tokens.accentPrimary else tokens.textSecondary,
        animationSpec = tween(durationMillis = 160, easing = FastOutSlowInEasing),
        label = "tab-tint",
    )
    val scale by animateFloatAsState(
        targetValue = if (selected) 1.06f else 1f,
        animationSpec = tween(durationMillis = 160, easing = FastOutSlowInEasing),
        label = "tab-scale",
    )
    Column(
        modifier = modifier
            .semantics {
                role = Role.Tab
                this.selected = selected
                contentDescription = label
            }
            .clickable(onClick = onClick)
            .padding(vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        InkIcon(
            icon = icon,
            contentDescription = null,
            tint = tint,
            size = 24.dp,
            modifier = Modifier.graphicsLayer {
                scaleX = scale
                scaleY = scale
            },
        )
        Spacer(modifier = Modifier.height(2.dp))
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
            color = tint,
        )
        Spacer(modifier = Modifier.height(3.dp))
        if (selected) {
            SquiggleLine(
                modifier = Modifier
                    .width(30.dp)
                    .height(5.dp),
                color = tokens.accentPrimary,
                strokeWidth = 2.dp,
            )
        } else {
            Spacer(modifier = Modifier.height(5.dp))
        }
    }
}

@Composable
private fun SplashView() {
    val tokens = TelekinTheme.tokens
    val transition = rememberInfiniteTransition(label = "splash")
    val angle by transition.animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1200, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "splash-arc",
    )
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .paperDots(tokens.textPrimary, alpha = if (tokens.isDark) 0.05f else 0.07f),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Box(
                modifier = Modifier
                    .size(84.dp)
                    .inkSurface(
                        fill = tokens.surface,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.6.dp,
                        radius = 34.dp,
                        seed = 5,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                InkIcon(
                    icon = LucideIcons.Sparkles,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    size = 38.dp,
                )
            }
            Spacer(modifier = Modifier.height(20.dp))
            Text(
                text = "Telekin",
                style = MaterialTheme.typography.displayLarge,
                fontWeight = FontWeight.Bold,
                color = tokens.textPrimary,
            )
            Spacer(modifier = Modifier.height(6.dp))
            SquiggleLine(
                modifier = Modifier
                    .width(112.dp)
                    .height(7.dp),
                color = tokens.accentPrimary,
                strokeWidth = 2.2.dp,
            )
            Spacer(modifier = Modifier.height(26.dp))
            Canvas(modifier = Modifier.size(26.dp)) {
                val stroke = Stroke(width = 2.4.dp.toPx(), cap = StrokeCap.Round)
                drawCircle(color = tokens.accentPrimary.copy(alpha = 0.2f), style = stroke)
                rotate(degrees = angle) {
                    drawArc(
                        color = tokens.accentPrimary,
                        startAngle = -80f,
                        sweepAngle = 210f,
                        useCenter = false,
                        style = stroke,
                    )
                }
            }
            Spacer(modifier = Modifier.height(10.dp))
            Text(
                text = "正在加载...",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.textSecondary,
            )
        }
    }
}
