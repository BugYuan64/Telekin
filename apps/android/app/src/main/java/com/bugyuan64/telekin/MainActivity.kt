package com.bugyuan64.telekin

import android.Manifest
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.view.KeyEvent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.input.KeyActionListener
import com.bugyuan64.telekin.input.KeyController
import com.bugyuan64.telekin.ui.auth.AuthScreen
import com.bugyuan64.telekin.ui.devices.DevicesScreen
import com.bugyuan64.telekin.ui.session.SessionScreen
import com.bugyuan64.telekin.ui.settings.SettingsScreen
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import uniffi.telekin_core.FfiSessionState

private enum class MainTab(val label: String) {
    DEVICES("设备"),
    SETTINGS("设置"),
}

/**
 * Single-activity Jetpack Compose host managing orientation, immersive fullscreen,
 * runtime notification permissions, hardware keyboard forwarding, and top-level navigation.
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
            // Foreground service continues running regardless of user grant; notification visibility follows OS policy.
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
                onSessionModeChanged = { inSession, isDark ->
                    applyWindowMode(inSession = inSession, isDarkTheme = isDark)
                },
                onHardwareKeyboardStateChanged = { active, suppressed ->
                    hardwareKeyboardActive = active
                    suppressHardwareKeyboard = suppressed
                },
                onRequestSessionNotificationPermission = {
                    maybeRequestPostNotificationsPermission()
                },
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
            coreBridge.stopRunningMacro()
            if (hardwareKeyboardActive) {
                keyController.releaseAll()
                coreBridge.releaseAllKeys()
            }
        }
    }

    override fun onStop() {
        coreBridge.stopRunningMacro()
        if (hardwareKeyboardActive) {
            keyController.releaseAll()
            coreBridge.releaseAllKeys()
        }
        super.onStop()
    }

    private fun maybeRequestPostNotificationsPermission() {
        if (notificationPermissionRequested) return
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
        val granted = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
        if (!granted) {
            notificationPermissionRequested = true
            notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    private fun applyWindowMode(inSession: Boolean, isDarkTheme: Boolean) {
        val insetsController = WindowInsetsControllerCompat(window, window.decorView)
        if (inSession) {
            if (requestedOrientation != ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE) {
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            }
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            insetsController.systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            insetsController.hide(WindowInsetsCompat.Type.systemBars())
            insetsController.isAppearanceLightStatusBars = false
            insetsController.isAppearanceLightNavigationBars = false
        } else {
            if (requestedOrientation != ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED) {
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            }
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            insetsController.show(WindowInsetsCompat.Type.systemBars())
            insetsController.isAppearanceLightStatusBars = !isDarkTheme
            insetsController.isAppearanceLightNavigationBars = !isDarkTheme
        }
    }
}

@Composable
private fun TelekinRoot(
    coreBridge: CoreBridge,
    onSessionModeChanged: (inSession: Boolean, isDark: Boolean) -> Unit,
    onHardwareKeyboardStateChanged: (active: Boolean, suppressed: Boolean) -> Unit,
    onRequestSessionNotificationPermission: () -> Unit,
) {
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val initializing by coreBridge.initializing.collectAsState()
    val user by coreBridge.user.collectAsState()
    val sessionState by coreBridge.sessionState.collectAsState()

    var selectedTab by rememberSaveable { mutableStateOf(MainTab.DEVICES) }
    var suppressHardwareKeys by rememberSaveable { mutableStateOf(false) }

    val inSessionRoute = user != null && (
        CoreBridge.isSessionActive(sessionState) || sessionState == FfiSessionState.FAILED
        )

    LaunchedEffect(inSessionRoute, prefs.darkTheme) {
        onSessionModeChanged(inSessionRoute, prefs.darkTheme)
    }

    LaunchedEffect(sessionState) {
        if (CoreBridge.isSessionActive(sessionState)) {
            onRequestSessionNotificationPermission()
        }
    }

    LaunchedEffect(sessionState, suppressHardwareKeys) {
        onHardwareKeyboardStateChanged(
            sessionState == FfiSessionState.CONNECTED,
            suppressHardwareKeys,
        )
    }

    TelekinTheme(darkTheme = prefs.darkTheme) {
        val tokens = TelekinTheme.tokens
        Surface(
            modifier = Modifier.fillMaxSize(),
            color = tokens.canvas,
            contentColor = tokens.textPrimary,
        ) {
            when {
                initializing && user == null -> {
                    SplashRestoreView()
                }

                user == null -> {
                    AuthScreen(coreBridge = coreBridge)
                }

                inSessionRoute -> {
                    SessionScreen(
                        coreBridge = coreBridge,
                        onSuppressHardwareKeyboardChanged = { suppressed ->
                            suppressHardwareKeys = suppressed
                        },
                    )
                }

                else -> {
                    Scaffold(
                        containerColor = tokens.canvas,
                        bottomBar = {
                            NavigationBar(
                                containerColor = tokens.surface,
                                contentColor = tokens.textPrimary,
                            ) {
                                NavigationBarItem(
                                    selected = selectedTab == MainTab.DEVICES,
                                    onClick = { selectedTab = MainTab.DEVICES },
                                    icon = {
                                        Icon(
                                            imageVector = Icons.Rounded.Computer,
                                            contentDescription = MainTab.DEVICES.label,
                                        )
                                    },
                                    label = { Text(MainTab.DEVICES.label) },
                                    colors = NavigationBarItemDefaults.colors(
                                        selectedIconColor = tokens.accentPrimary,
                                        selectedTextColor = tokens.accentPrimary,
                                        unselectedIconColor = tokens.textSecondary,
                                        unselectedTextColor = tokens.textSecondary,
                                        indicatorColor = tokens.accentPrimary.copy(alpha = 0.14f),
                                    ),
                                )
                                NavigationBarItem(
                                    selected = selectedTab == MainTab.SETTINGS,
                                    onClick = { selectedTab = MainTab.SETTINGS },
                                    icon = {
                                        Icon(
                                            imageVector = Icons.Rounded.Settings,
                                            contentDescription = MainTab.SETTINGS.label,
                                        )
                                    },
                                    label = { Text(MainTab.SETTINGS.label) },
                                    colors = NavigationBarItemDefaults.colors(
                                        selectedIconColor = tokens.accentPrimary,
                                        selectedTextColor = tokens.accentPrimary,
                                        unselectedIconColor = tokens.textSecondary,
                                        unselectedTextColor = tokens.textSecondary,
                                        indicatorColor = tokens.accentPrimary.copy(alpha = 0.14f),
                                    ),
                                )
                            }
                        },
                    ) { innerPadding ->
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(innerPadding),
                        ) {
                            when (selectedTab) {
                                MainTab.DEVICES -> DevicesScreen(coreBridge = coreBridge)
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
private fun SplashRestoreView() {
    val tokens = TelekinTheme.tokens
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(tokens.canvas),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Box(
                modifier = Modifier
                    .size(56.dp)
                    .background(tokens.accentPrimary.copy(alpha = 0.15f), RoundedCornerShape(16.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Computer,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    modifier = Modifier.size(30.dp),
                )
            }
            Spacer(modifier = Modifier.height(16.dp))
            Text(
                text = "Telekin",
                style = MaterialTheme.typography.headlineMedium,
                fontWeight = FontWeight.Bold,
                color = tokens.textPrimary,
            )
            Spacer(modifier = Modifier.height(12.dp))
            CircularProgressIndicator(
                modifier = Modifier.size(24.dp),
                strokeWidth = 2.5.dp,
                color = tokens.accentPrimary,
            )
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = "正在恢复会话...",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.textSecondary,
            )
        }
    }
}
