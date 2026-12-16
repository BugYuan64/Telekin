package com.bugyuan64.telekin.ui.auth

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.DesktopWindows
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import com.bugyuan64.telekin.BuildConfig
import com.bugyuan64.telekin.R
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private enum class AuthTab(val label: String) {
    LOGIN("登录"),
    REGISTER("注册"),
    RESET("找回密码"),
}

@Composable
fun AuthScreen(
    coreBridge: CoreBridge,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val authBusy by coreBridge.authBusy.collectAsState()
    val errorMessage by coreBridge.errorMessage.collectAsState()
    val cachedEmail by coreBridge.cachedEmail.collectAsState()
    val secureStorageAvailable by coreBridge.secureStorageAvailable.collectAsState()
    val scope = rememberCoroutineScope()

    var activeTab by rememberSaveable { mutableStateOf(AuthTab.LOGIN) }
    var email by rememberSaveable { mutableStateOf("") }
    // Keep credentials and OTPs out of Android SavedState Bundle.
    var password by remember { mutableStateOf("") }
    var displayName by rememberSaveable { mutableStateOf("") }
    var emailCode by remember { mutableStateOf("") }
    var passwordVisible by remember { mutableStateOf(false) }

    var registerCooldown by rememberSaveable { mutableIntStateOf(0) }
    var resetCooldown by rememberSaveable { mutableIntStateOf(0) }
    var sendingCode by remember { mutableStateOf(false) }
    var infoBanner by rememberSaveable { mutableStateOf<String?>(null) }

    var serverExpanded by rememberSaveable { mutableStateOf(false) }
    var serverUrlDraft by rememberSaveable(prefs.signalingWsUrl) {
        mutableStateOf(prefs.signalingWsUrl)
    }
    var serverUrlError by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(cachedEmail) {
        if (email.isBlank() && cachedEmail.isNotBlank()) {
            email = cachedEmail
        }
    }

    LaunchedEffect(registerCooldown) {
        if (registerCooldown > 0) {
            delay(1_000L)
            registerCooldown -= 1
        }
    }

    LaunchedEffect(resetCooldown) {
        if (resetCooldown > 0) {
            delay(1_000L)
            resetCooldown -= 1
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.canvas)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 28.dp),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .widthIn(max = 440.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            // Brand mark
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center,
            ) {
                Box(
                    modifier = Modifier
                        .size(44.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .background(tokens.accentPrimary.copy(alpha = 0.16f)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.DesktopWindows,
                        contentDescription = null,
                        tint = tokens.accentPrimary,
                        modifier = Modifier.size(24.dp),
                    )
                }
                Spacer(modifier = Modifier.width(12.dp))
                Column {
                    Text(
                        text = "Telekin",
                        style = MaterialTheme.typography.headlineMedium,
                        fontWeight = FontWeight.Bold,
                        color = tokens.textPrimary,
                    )
                    Text(
                        text = "原生低延迟 Windows 远程控制",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.textSecondary,
                    )
                }
            }

            Spacer(modifier = Modifier.height(22.dp))

            // Main Auth Card
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(18.dp),
                color = tokens.surface,
                border = BorderStroke(1.dp, tokens.borderSubtle),
                shadowElevation = 2.dp,
            ) {
                Column(
                    modifier = Modifier.padding(20.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    // Segmented Tabs
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(12.dp))
                            .background(tokens.elevated)
                            .padding(4.dp),
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        AuthTab.entries.forEach { tab ->
                            val selected = activeTab == tab
                            Box(
                                modifier = Modifier
                                    .weight(1f)
                                    .clip(RoundedCornerShape(9.dp))
                                    .background(
                                        if (selected) tokens.surface else tokens.elevated,
                                    )
                                    .clickable {
                                        activeTab = tab
                                        infoBanner = null
                                        coreBridge.clearError()
                                    }
                                    .padding(vertical = 9.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    text = tab.label,
                                    style = MaterialTheme.typography.labelLarge,
                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                    color = if (selected) tokens.accentPrimary else tokens.textSecondary,
                                )
                            }
                        }
                    }

                    // Secure storage unavailable notice
                    if (!secureStorageAvailable) {
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = tokens.statusWarn.copy(alpha = 0.14f),
                            border = BorderStroke(1.dp, tokens.statusWarn.copy(alpha = 0.45f)),
                        ) {
                            Text(
                                text = stringResource(R.string.error_secure_storage_unavailable),
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.statusWarn,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                            )
                        }
                    }

                    // Error banner
                    if (!errorMessage.isNullOrBlank()) {
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = tokens.statusDanger.copy(alpha = 0.14f),
                            border = BorderStroke(1.dp, tokens.statusDanger.copy(alpha = 0.45f)),
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = errorMessage.orEmpty(),
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.statusDanger,
                                    modifier = Modifier.weight(1f),
                                )
                                IconButton(
                                    onClick = { coreBridge.clearError() },
                                    modifier = Modifier.size(28.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Close,
                                        contentDescription = "关闭错误提示",
                                        tint = tokens.statusDanger,
                                        modifier = Modifier.size(16.dp),
                                    )
                                }
                            }
                        }
                    }

                    // Success / Info banner
                    if (!infoBanner.isNullOrBlank()) {
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = tokens.statusOk.copy(alpha = 0.14f),
                            border = BorderStroke(1.dp, tokens.statusOk.copy(alpha = 0.45f)),
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = infoBanner.orEmpty(),
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.statusOk,
                                    modifier = Modifier.weight(1f),
                                )
                                IconButton(
                                    onClick = { infoBanner = null },
                                    modifier = Modifier.size(28.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Close,
                                        contentDescription = "关闭提示",
                                        tint = tokens.statusOk,
                                        modifier = Modifier.size(16.dp),
                                    )
                                }
                            }
                        }
                    }

                    // Email field
                    OutlinedTextField(
                        value = email,
                        onValueChange = { email = it },
                        label = { Text("邮箱地址") },
                        placeholder = { Text("name@example.com") },
                        singleLine = true,
                        enabled = !authBusy,
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Email,
                            imeAction = ImeAction.Next,
                        ),
                        modifier = Modifier.fillMaxWidth(),
                    )

                    // Verification code row for Register / Reset
                    if (activeTab == AuthTab.REGISTER || activeTab == AuthTab.RESET) {
                        val activeCooldown = if (activeTab == AuthTab.REGISTER) {
                            registerCooldown
                        } else {
                            resetCooldown
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            OutlinedTextField(
                                value = emailCode,
                                onValueChange = { raw ->
                                    emailCode = raw.filter { it.isDigit() }.take(6)
                                },
                                label = { Text("6 位邮箱验证码") },
                                singleLine = true,
                                enabled = !authBusy,
                                keyboardOptions = KeyboardOptions(
                                    keyboardType = KeyboardType.Number,
                                    imeAction = ImeAction.Next,
                                ),
                                modifier = Modifier.weight(1f),
                            )
                            OutlinedButton(
                                onClick = {
                                    if (sendingCode || activeCooldown > 0) return@OutlinedButton
                                    scope.launch {
                                        sendingCode = true
                                        infoBanner = null
                                        val res = if (activeTab == AuthTab.REGISTER) {
                                            coreBridge.requestRegisterCode(email)
                                        } else {
                                            coreBridge.requestPasswordReset(email)
                                        }
                                        sendingCode = false
                                        res.onSuccess { codeRes ->
                                            val secs = codeRes.cooldownSecs.toInt().coerceIn(30, 300)
                                            if (activeTab == AuthTab.REGISTER) {
                                                registerCooldown = secs
                                            } else {
                                                resetCooldown = secs
                                            }
                                            infoBanner = "验证码已发送至邮箱，请在 ${codeRes.expiresInSecs / 60u} 分钟内完成验证"
                                        }
                                    }
                                },
                                enabled = !authBusy && !sendingCode && activeCooldown == 0 && email.isNotBlank(),
                                shape = RoundedCornerShape(10.dp),
                                modifier = Modifier.height(52.dp),
                            ) {
                                if (sendingCode) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(16.dp),
                                        strokeWidth = 2.dp,
                                    )
                                } else {
                                    Text(
                                        text = if (activeCooldown > 0) "${activeCooldown}s" else "获取验证码",
                                        style = MaterialTheme.typography.labelLarge,
                                    )
                                }
                            }
                        }
                    }

                    // Display name (Register only)
                    if (activeTab == AuthTab.REGISTER) {
                        OutlinedTextField(
                            value = displayName,
                            onValueChange = { displayName = it },
                            label = { Text("昵称（可选）") },
                            singleLine = true,
                            enabled = !authBusy,
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }

                    // Password / New Password
                    val submitAction: () -> Unit = {
                        when (activeTab) {
                            AuthTab.LOGIN -> coreBridge.login(email, password)
                            AuthTab.REGISTER -> coreBridge.register(
                                email = email,
                                password = password,
                                displayName = displayName,
                                code = emailCode,
                            )

                            AuthTab.RESET -> {
                                scope.launch {
                                    val res = coreBridge.confirmPasswordReset(
                                        email = email,
                                        code = emailCode,
                                        newPassword = password,
                                    )
                                    res.onSuccess {
                                        password = ""
                                        emailCode = ""
                                        activeTab = AuthTab.LOGIN
                                        infoBanner = "密码已重置，请使用新密码登录"
                                    }
                                }
                            }
                        }
                    }

                    val canSubmit = !authBusy && email.isNotBlank() && password.isNotBlank() &&
                        (activeTab == AuthTab.LOGIN || emailCode.length >= 4)

                    OutlinedTextField(
                        value = password,
                        onValueChange = { password = it },
                        label = {
                            Text(if (activeTab == AuthTab.RESET) "新密码" else "密码")
                        },
                        singleLine = true,
                        enabled = !authBusy,
                        visualTransformation = if (passwordVisible) {
                            VisualTransformation.None
                        } else {
                            PasswordVisualTransformation()
                        },
                        trailingIcon = {
                            IconButton(onClick = { passwordVisible = !passwordVisible }) {
                                Icon(
                                    imageVector = if (passwordVisible) {
                                        Icons.Rounded.VisibilityOff
                                    } else {
                                        Icons.Rounded.Visibility
                                    },
                                    contentDescription = "切换密码可见",
                                )
                            }
                        },
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Password,
                            imeAction = ImeAction.Done,
                        ),
                        keyboardActions = KeyboardActions(
                            onDone = {
                                if (canSubmit) {
                                    submitAction()
                                }
                            },
                        ),
                        modifier = Modifier.fillMaxWidth(),
                    )

                    Spacer(modifier = Modifier.height(2.dp))

                    // Primary submit button
                    Button(
                        onClick = submitAction,
                        enabled = canSubmit,
                        shape = RoundedCornerShape(12.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = tokens.accentPrimary,
                            contentColor = tokens.accentForeground,
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(48.dp),
                    ) {
                        if (authBusy) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(20.dp),
                                strokeWidth = 2.dp,
                                color = tokens.accentForeground,
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                        }
                        Text(
                            text = when (activeTab) {
                                AuthTab.LOGIN -> if (authBusy) "正在登录..." else "登录"
                                AuthTab.REGISTER -> if (authBusy) "正在注册..." else "创建账号"
                                AuthTab.RESET -> if (authBusy) "正在重置..." else "确认重置密码"
                            },
                            style = MaterialTheme.typography.titleMedium,
                        )
                    }
                }
            }

            Spacer(modifier = Modifier.height(14.dp))

            // Expandable Server URL Editor
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(14.dp),
                color = tokens.surface,
                border = BorderStroke(1.dp, tokens.borderSubtle),
            ) {
                Column(modifier = Modifier.fillMaxWidth()) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable { serverExpanded = !serverExpanded }
                            .padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Dns,
                            contentDescription = null,
                            tint = tokens.textSecondary,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = "信令服务器地址",
                                style = MaterialTheme.typography.labelLarge,
                                color = tokens.textPrimary,
                            )
                            Text(
                                text = prefs.signalingWsUrl,
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.textSecondary,
                                maxLines = 1,
                            )
                        }
                        Icon(
                            imageVector = if (serverExpanded) {
                                Icons.Rounded.ExpandLess
                            } else {
                                Icons.Rounded.ExpandMore
                            },
                            contentDescription = "展开服务器设置",
                            tint = tokens.textSecondary,
                        )
                    }

                    AnimatedVisibility(visible = serverExpanded) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(start = 16.dp, end = 16.dp, bottom = 14.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            OutlinedTextField(
                                value = serverUrlDraft,
                                onValueChange = {
                                    serverUrlDraft = it
                                    serverUrlError = null
                                },
                                label = { Text("WSS / HTTPS 地址") },
                                placeholder = { Text(BuildConfig.DEFAULT_SIGNALING_WS_URL) },
                                isError = serverUrlError != null,
                                supportingText = serverUrlError?.let { err ->
                                    {
                                        Text(
                                            text = err,
                                            color = tokens.statusDanger,
                                        )
                                    }
                                },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.End,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                TextButton(
                                    onClick = {
                                        coreBridge.updateSignalingUrl(BuildConfig.DEFAULT_SIGNALING_WS_URL)
                                            .onSuccess { normalized ->
                                                serverUrlDraft = normalized
                                                serverUrlError = null
                                                serverExpanded = false
                                                infoBanner = "已恢复默认服务器地址"
                                            }
                                            .onFailure { err ->
                                                infoBanner = null
                                                serverUrlError = err.message ?: "默认服务器地址无效"
                                            }
                                    },
                                ) {
                                    Text("恢复默认")
                                }
                                Spacer(modifier = Modifier.width(8.dp))
                                Button(
                                    onClick = {
                                        coreBridge.updateSignalingUrl(serverUrlDraft)
                                            .onSuccess { normalized ->
                                                serverUrlDraft = normalized
                                                serverUrlError = null
                                                serverExpanded = false
                                                infoBanner = "服务器地址已保存"
                                            }
                                            .onFailure { err ->
                                                infoBanner = null
                                                serverUrlError = err.message ?: "服务器地址无效"
                                            }
                                    },
                                    shape = RoundedCornerShape(10.dp),
                                ) {
                                    Text("保存")
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
