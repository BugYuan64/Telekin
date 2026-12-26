import java.io.File
import java.nio.file.Files

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

val telekinDefaultSignalingUrl: String =
    (project.findProperty("TELEKIN_DEFAULT_SIGNALING_WS_URL") as String?)
        ?.takeIf { it.isNotBlank() }
        ?: System.getenv("TELEKIN_DEFAULT_SIGNALING_WS_URL")?.takeIf { it.isNotBlank() }
        ?: "wss://remote.yuanhouse.icu/ws"

fun resolveConfigValue(propName: String, envNames: List<String>): String? {
    val fromProp = (project.findProperty(propName) as String?)?.trim()?.takeIf { it.isNotEmpty() }
    if (fromProp != null) return fromProp
    for (envName in envNames) {
        val fromEnv = System.getenv(envName)?.trim()?.takeIf { it.isNotEmpty() }
        if (fromEnv != null) return fromEnv
    }
    return null
}

val releaseKeystorePath = resolveConfigValue(
    "TELEKIN_KEYSTORE_PATH",
    listOf("TELEKIN_KEYSTORE_PATH", "ANDROID_KEYSTORE_PATH"),
)
val releaseKeystorePassword = resolveConfigValue(
    "TELEKIN_KEYSTORE_PASSWORD",
    listOf("TELEKIN_KEYSTORE_PASSWORD", "ANDROID_KEYSTORE_PASSWORD"),
)
val releaseKeyAlias = resolveConfigValue(
    "TELEKIN_KEY_ALIAS",
    listOf("TELEKIN_KEY_ALIAS", "ANDROID_KEY_ALIAS"),
)
val releaseKeyPassword = resolveConfigValue(
    "TELEKIN_KEY_PASSWORD",
    listOf("TELEKIN_KEY_PASSWORD", "ANDROID_KEY_PASSWORD"),
) ?: releaseKeystorePassword

val requireReleaseSigning = resolveConfigValue(
    "TELEKIN_REQUIRE_RELEASE_SIGNING",
    listOf("TELEKIN_REQUIRE_RELEASE_SIGNING"),
)?.equals("true", ignoreCase = true) == true

val packagingRequested = gradle.startParameter.taskNames.any { task ->
    val name = task.substringAfterLast(':').lowercase()
    name.startsWith("assemble") ||
        name.startsWith("bundle") ||
        name.startsWith("install") ||
        name.startsWith("package")
}

val hasReleaseSigning = !releaseKeystorePath.isNullOrBlank() &&
    !releaseKeystorePassword.isNullOrBlank() &&
    !releaseKeyAlias.isNullOrBlank() &&
    !releaseKeyPassword.isNullOrBlank()

if ((requireReleaseSigning || packagingRequested) && !hasReleaseSigning) {
    throw GradleException(
        "APK packaging requires Android signing credentials (fail-closed, single signing key). " +
            "Set TELEKIN_KEYSTORE_PATH, TELEKIN_KEYSTORE_PASSWORD, TELEKIN_KEY_ALIAS, and TELEKIN_KEY_PASSWORD " +
            "(or ANDROID_KEYSTORE_PATH / ANDROID_KEYSTORE_PASSWORD / ANDROID_KEY_ALIAS / ANDROID_KEY_PASSWORD).",
    )
}
if (hasReleaseSigning && !File(releaseKeystorePath!!).isFile) {
    throw GradleException("Configured release keystore file does not exist: $releaseKeystorePath")
}

android {
    namespace = "com.bugyuan64.telekin"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.bugyuan64.telekin"
        minSdk = 29
        targetSdk = 35
        versionCode = 1211
        versionName = "0.12.11"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        buildConfigField("String", "DEFAULT_SIGNALING_WS_URL", "\"$telekinDefaultSignalingUrl\"")

        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a")
        }
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = File(releaseKeystorePath!!)
                storePassword = releaseKeystorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
                enableV1Signing = true
                enableV2Signing = true
                enableV3Signing = true
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
        debug {
            isMinifyEnabled = false
            // 配置了发布密钥时，debug 与 release 使用同一签名证书，避免本机/CI 构建签名不一致。
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

val repoRootDir: File = rootProject.projectDir.parentFile.parentFile
val committedUniffiBindingFile: File = file("src/main/java/uniffi/telekin_core/telekin_core.kt")

fun resolveCargoTargetDir(): String {
    val configured = System.getenv("CARGO_TARGET_DIR")?.trim()?.takeIf { it.isNotEmpty() }
    if (configured != null) return configured
    val isWindows = System.getProperty("os.name").orEmpty().lowercase().contains("win")
    return if (isWindows) {
        File(System.getProperty("java.io.tmpdir"), "telekin-target").absolutePath
    } else {
        File(repoRootDir, "target").absolutePath
    }
}

fun resolveHostUniffiLibraryPath(cargoTargetDir: String): File {
    val explicit = resolveConfigValue("TELEKIN_UNIFFI_LIB_PATH", listOf("TELEKIN_UNIFFI_LIB_PATH"))
    if (explicit != null) {
        val f = File(explicit)
        if (!f.isFile) throw GradleException("TELEKIN_UNIFFI_LIB_PATH does not exist: $explicit")
        return f
    }
    val osName = System.getProperty("os.name").orEmpty().lowercase()
    val libName = when {
        osName.contains("win") -> "telekin_core.dll"
        osName.contains("mac") -> "libtelekin_core.dylib"
        else -> "libtelekin_core.so"
    }
    return File(cargoTargetDir, "debug/$libName")
}

fun ensureHostUniffiCdylib(targetDir: String): File {
    val libFile = resolveHostUniffiLibraryPath(targetDir)
    if (resolveConfigValue("TELEKIN_UNIFFI_LIB_PATH", listOf("TELEKIN_UNIFFI_LIB_PATH")) == null) {
        project.exec {
            workingDir = repoRootDir
            environment("CARGO_TARGET_DIR", targetDir)
            commandLine("cargo", "build", "-p", "telekin-ffi", "--lib")
        }
    }
    if (!libFile.isFile) {
        throw GradleException("Expected unstripped UniFFI host cdylib at ${libFile.absolutePath}")
    }
    return libFile
}

tasks.register("generateUniffiBindings") {
    group = "telekin"
    description = "Builds unstripped host telekin-ffi cdylib and regenerates UniFFI Kotlin bindings into src/main/java."

    doLast {
        val targetDir = resolveCargoTargetDir()
        val libFile = ensureHostUniffiCdylib(targetDir)
        project.exec {
            workingDir = repoRootDir
            environment("CARGO_TARGET_DIR", targetDir)
            commandLine(
                "cargo",
                "run",
                "-p",
                "telekin-ffi",
                "--bin",
                "uniffi-bindgen",
                "--",
                "generate",
                "--library",
                libFile.absolutePath,
                "--language",
                "kotlin",
                "--out-dir",
                file("src/main/java").absolutePath,
                "--no-format",
            )
        }
    }
}

tasks.register("verifyUniffiBindings") {
    group = "verification"
    description = "Verifies committed uniffi/telekin_core/telekin_core.kt matches freshly generated UniFFI bindings."

    doLast {
        if (!committedUniffiBindingFile.isFile) {
            throw GradleException("Missing committed UniFFI binding: ${committedUniffiBindingFile.absolutePath}")
        }
        val targetDir = resolveCargoTargetDir()
        val libFile = ensureHostUniffiCdylib(targetDir)
        // 使用系统临时目录并在校验后删除，避免每次构建在项目内留下 uniffi-verify 副本。
        val tmpOut = Files.createTempDirectory("telekin-uniffi-verify").toFile()
        try {
            project.exec {
                workingDir = repoRootDir
                environment("CARGO_TARGET_DIR", targetDir)
                commandLine(
                    "cargo",
                    "run",
                    "-p",
                    "telekin-ffi",
                    "--bin",
                    "uniffi-bindgen",
                    "--",
                    "generate",
                    "--library",
                    libFile.absolutePath,
                    "--language",
                    "kotlin",
                    "--out-dir",
                    tmpOut.absolutePath,
                    "--no-format",
                )
            }

            val generatedFile = File(tmpOut, "uniffi/telekin_core/telekin_core.kt")
            if (!generatedFile.isFile) {
                throw GradleException("uniffi-bindgen did not produce ${generatedFile.absolutePath}")
            }

            val expectedText = generatedFile.readText(Charsets.UTF_8).replace("\r\n", "\n")
            val actualText = committedUniffiBindingFile.readText(Charsets.UTF_8).replace("\r\n", "\n")
            if (expectedText != actualText) {
                throw GradleException(
                    "UniFFI Kotlin bindings are out of date with ${libFile.name}! " +
                        "Run `./gradlew :app:generateUniffiBindings` and commit the updated telekin_core.kt.",
                )
            }
            logger.lifecycle("UniFFI Kotlin bindings verified in sync with ${libFile.absolutePath}")
        } finally {
            tmpOut.deleteRecursively()
        }
    }
}

if ((project.findProperty("telekin.verifyUniffiBindings") as? String)?.equals("true", ignoreCase = true) == true) {
    tasks.named("preBuild") {
        dependsOn("verifyUniffiBindings")
    }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2024.10.01")
    implementation(composeBom)
    androidTestImplementation(composeBom)

    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("androidx.lifecycle:lifecycle-service:2.8.7")

    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")

    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    implementation("androidx.security:security-crypto:1.1.0-alpha06")

    // Required by UniFFI Kotlin generated bindings to load libtelekin_core.so
    implementation("net.java.dev.jna:jna:5.15.0@aar")

    // QR scanning (offline ZXing + CameraX)
    val cameraxVersion = "1.3.4"
    implementation("androidx.camera:camera-core:$cameraxVersion")
    implementation("androidx.camera:camera-camera2:$cameraxVersion")
    implementation("androidx.camera:camera-lifecycle:$cameraxVersion")
    implementation("androidx.camera:camera-view:$cameraxVersion")
    implementation("com.google.zxing:core:3.5.3")

    debugImplementation("androidx.compose.ui:ui-tooling")
    debugImplementation("androidx.compose.ui:ui-test-manifest")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.9.0")
}
