package com.bugyuan64.telekin.data

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import java.io.File
import java.security.KeyStore
import java.util.UUID

/**
 * Snapshot of the persisted account credentials restored at app startup.
 */
data class StoredAuthSession(
    val accessToken: String,
    val email: String,
    val userId: String,
    val displayName: String,
    val serverUrl: String = "",
)

/**
 * Fail-closed, lazily-initialized store for account credentials and a stable per-install device UUID.
 *
 * Design guarantees:
 * - Zero Keystore or disk I/O runs in the constructor so `Application.onCreate()` never blocks
 *   the UI thread; call [warmUp] on `Dispatchers.IO` during startup.
 * - Credentials are persisted exclusively in [EncryptedSharedPreferences] backed by Android
 *   Keystore (`AES256_GCM`). If Keystore initialization fails (e.g., corrupted alias after
 *   backup/restore), one clean recovery resets the corrupted encrypted store and retries.
 * - If Keystore remains unavailable after recovery, this store fails CLOSED: secrets are NEVER
 *   written to plaintext [SharedPreferences] and live only in volatile process memory.
 * - Non-secret [deviceId] may fall back to a dedicated non-secret preferences file
 *   (`telekin_device_meta`) containing strictly `device_id`.
 * - Legacy plaintext stores (`telekin_tokens_fallback` and `telekin_core/session.json`) are
 *   proactively removed during initialization.
 */
class TokenStore(context: Context) {

    private val appContext: Context = context.applicationContext
    private val initLock = Any()
    private val sessionLock = Any()
    private val deviceIdLock = Any()

    @Volatile
    private var initialized: Boolean = false

    @Volatile
    private var encryptedPrefs: SharedPreferences? = null

    @Volatile
    private var encryptedFlag: Boolean = false

    @Volatile
    private var memorySession: StoredAuthSession? = null

    @Volatile
    private var cachedDeviceId: String? = null

    /**
     * True when credentials are backed by [EncryptedSharedPreferences], false when operating
     * fail-closed in volatile in-memory mode.
     */
    val isEncrypted: Boolean
        get() {
            ensureInitialized()
            return encryptedFlag
        }

    /**
     * Triggers lazy Android Keystore / [EncryptedSharedPreferences] initialization, legacy
     * plaintext cleanup, and [deviceId] pre-caching. Intended to be called off the main thread
     * (e.g., on `Dispatchers.IO`).
     */
    fun warmUp() {
        ensureInitialized()
        deviceId
    }

    var accessToken: String?
        get() {
            val prefs = ensureInitialized()
            return if (prefs != null) {
                readEncryptedString(prefs, KEY_ACCESS_TOKEN)
            } else {
                memorySession?.accessToken?.takeIf { it.isNotBlank() }
            }
        }
        set(value) {
            val clean = value?.trim()?.takeIf { it.isNotBlank() }
            val prefs = ensureInitialized()
            if (prefs != null) {
                val written = writeEncrypted(prefs) {
                    if (clean != null) {
                        putString(KEY_ACCESS_TOKEN, clean)
                    } else {
                        remove(KEY_ACCESS_TOKEN)
                    }
                }
                if (written) return
            }
            updateMemorySession { cur ->
                if (clean == null) {
                    cur?.copy(accessToken = "")?.takeIf { hasAnyMetadata(it) }
                } else {
                    (cur ?: emptyMemorySession()).copy(accessToken = clean)
                }
            }
        }

    var email: String?
        get() {
            val prefs = ensureInitialized()
            return if (prefs != null) {
                readEncryptedString(prefs, KEY_EMAIL)
            } else {
                memorySession?.email?.takeIf { it.isNotBlank() }
            }
        }
        set(value) {
            val clean = value?.trim()?.takeIf { it.isNotBlank() }
            val prefs = ensureInitialized()
            if (prefs != null) {
                val written = writeEncrypted(prefs) {
                    if (clean != null) {
                        putString(KEY_EMAIL, clean)
                    } else {
                        remove(KEY_EMAIL)
                    }
                }
                if (written) return
            }
            updateMemorySession { cur ->
                (cur ?: emptyMemorySession()).copy(email = clean.orEmpty())
                    .takeIf { it.accessToken.isNotBlank() || hasAnyMetadata(it) }
            }
        }

    var userId: String?
        get() {
            val prefs = ensureInitialized()
            return if (prefs != null) {
                readEncryptedString(prefs, KEY_USER_ID)
            } else {
                memorySession?.userId?.takeIf { it.isNotBlank() }
            }
        }
        set(value) {
            val clean = value?.trim()?.takeIf { it.isNotBlank() }
            val prefs = ensureInitialized()
            if (prefs != null) {
                val written = writeEncrypted(prefs) {
                    if (clean != null) {
                        putString(KEY_USER_ID, clean)
                    } else {
                        remove(KEY_USER_ID)
                    }
                }
                if (written) return
            }
            updateMemorySession { cur ->
                (cur ?: emptyMemorySession()).copy(userId = clean.orEmpty())
                    .takeIf { it.accessToken.isNotBlank() || hasAnyMetadata(it) }
            }
        }

    var displayName: String?
        get() {
            val prefs = ensureInitialized()
            return if (prefs != null) {
                readEncryptedString(prefs, KEY_DISPLAY_NAME)
            } else {
                memorySession?.displayName?.takeIf { it.isNotBlank() }
            }
        }
        set(value) {
            val clean = value?.trim()?.takeIf { it.isNotBlank() }
            val prefs = ensureInitialized()
            if (prefs != null) {
                val written = writeEncrypted(prefs) {
                    if (clean != null) {
                        putString(KEY_DISPLAY_NAME, clean)
                    } else {
                        remove(KEY_DISPLAY_NAME)
                    }
                }
                if (written) return
            }
            updateMemorySession { cur ->
                (cur ?: emptyMemorySession()).copy(displayName = clean.orEmpty())
                    .takeIf { it.accessToken.isNotBlank() || hasAnyMetadata(it) }
            }
        }

    var serverUrl: String?
        get() {
            val prefs = ensureInitialized()
            return if (prefs != null) {
                readEncryptedString(prefs, KEY_SERVER_URL)
            } else {
                memorySession?.serverUrl?.takeIf { it.isNotBlank() }
            }
        }
        set(value) {
            val clean = value?.trim()?.takeIf { it.isNotBlank() }
            val prefs = ensureInitialized()
            if (prefs != null) {
                val written = writeEncrypted(prefs) {
                    if (clean != null) {
                        putString(KEY_SERVER_URL, clean)
                    } else {
                        remove(KEY_SERVER_URL)
                    }
                }
                if (written) return
            }
            updateMemorySession { cur ->
                (cur ?: emptyMemorySession()).copy(serverUrl = clean.orEmpty())
                    .takeIf { it.accessToken.isNotBlank() || hasAnyMetadata(it) }
            }
        }

    /**
     * Stable non-secret device UUID persisted across sessions and sign-outs.
     * Stored in encrypted prefs when available, or in a dedicated non-secret prefs file
     * (`telekin_device_meta`) containing strictly `device_id`.
     */
    val deviceId: String
        get() {
            cachedDeviceId?.let { return it }
            synchronized(deviceIdLock) {
                cachedDeviceId?.let { return it }
                val encPrefs = ensureInitialized()
                val fromEncrypted = encPrefs?.let { readEncryptedString(it, KEY_DEVICE_ID) }
                if (fromEncrypted != null) {
                    cachedDeviceId = fromEncrypted
                    return fromEncrypted
                }

                val metaPrefs = appContext.getSharedPreferences(DEVICE_META_PREFS_NAME, Context.MODE_PRIVATE)
                val fromMeta = metaPrefs.getString(KEY_DEVICE_ID, null)?.takeIf { it.isNotBlank() }
                if (fromMeta != null) {
                    if (encPrefs != null) {
                        writeEncrypted(encPrefs) { putString(KEY_DEVICE_ID, fromMeta) }
                    }
                    cachedDeviceId = fromMeta
                    return fromMeta
                }

                val generated = UUID.randomUUID().toString()
                val persistedEncrypted = encPrefs != null &&
                    writeEncrypted(encPrefs) { putString(KEY_DEVICE_ID, generated) }
                if (!persistedEncrypted) {
                    metaPrefs.edit().putString(KEY_DEVICE_ID, generated).apply()
                }
                cachedDeviceId = generated
                return generated
            }
        }

    fun hasSession(): Boolean = accessToken != null

    fun loadSession(): StoredAuthSession? {
        val prefs = ensureInitialized()
        if (prefs != null) {
            return try {
                val token = prefs.getString(KEY_ACCESS_TOKEN, null)?.takeIf { it.isNotBlank() }
                    ?: return null
                StoredAuthSession(
                    accessToken = token,
                    email = prefs.getString(KEY_EMAIL, null)?.takeIf { it.isNotBlank() }.orEmpty(),
                    userId = prefs.getString(KEY_USER_ID, null)?.takeIf { it.isNotBlank() }.orEmpty(),
                    displayName = prefs.getString(KEY_DISPLAY_NAME, null)?.takeIf { it.isNotBlank() }.orEmpty(),
                    serverUrl = prefs.getString(KEY_SERVER_URL, null)?.takeIf { it.isNotBlank() }.orEmpty(),
                )
            } catch (t: Throwable) {
                downgradeToMemoryOnly("Failed to read encrypted session", t)
                memorySession?.takeIf { it.accessToken.isNotBlank() }
            }
        }
        return memorySession?.takeIf { it.accessToken.isNotBlank() }
    }

    /**
     * Returns the stored session only if its bound [StoredAuthSession.serverUrl] is non-blank and
     * matches [normalizedServerUrl], preventing credentials from leaking across signaling servers.
     */
    fun loadSessionForServer(normalizedServerUrl: String): StoredAuthSession? {
        val target = normalizedServerUrl.trim()
        if (target.isEmpty()) return null
        val stored = loadSession() ?: return null
        val boundServer = stored.serverUrl.trim()
        if (boundServer.isEmpty() || boundServer != target) {
            return null
        }
        return stored
    }

    fun saveSession(
        accessToken: String,
        email: String,
        userId: String,
        displayName: String,
        serverUrl: String = "",
    ) {
        val cleanToken = accessToken.trim()
        val cleanEmail = email.trim()
        val cleanUserId = userId.trim()
        val cleanDisplayName = displayName.trim()
        val cleanServerUrl = serverUrl.trim()

        val prefs = ensureInitialized()
        if (prefs != null) {
            val written = writeEncrypted(prefs) {
                putString(KEY_ACCESS_TOKEN, cleanToken)
                putString(KEY_EMAIL, cleanEmail)
                putString(KEY_USER_ID, cleanUserId)
                putString(KEY_DISPLAY_NAME, cleanDisplayName)
                putString(KEY_SERVER_URL, cleanServerUrl)
            }
            if (written) {
                synchronized(sessionLock) {
                    memorySession = null
                }
                return
            }
        }

        // Fail-closed: never write credentials to plaintext SharedPreferences.
        synchronized(sessionLock) {
            memorySession = if (cleanToken.isNotEmpty()) {
                StoredAuthSession(
                    accessToken = cleanToken,
                    email = cleanEmail,
                    userId = cleanUserId,
                    displayName = cleanDisplayName,
                    serverUrl = cleanServerUrl,
                )
            } else {
                null
            }
        }
    }

    /** Clears authenticated credentials while preserving [deviceId]. */
    fun clearSession() {
        synchronized(sessionLock) {
            memorySession = null
        }
        val prefs = ensureInitialized() ?: return
        writeEncrypted(prefs) {
            remove(KEY_ACCESS_TOKEN)
            remove(KEY_EMAIL)
            remove(KEY_USER_ID)
            remove(KEY_DISPLAY_NAME)
            remove(KEY_SERVER_URL)
        }
    }

    private fun ensureInitialized(): SharedPreferences? {
        if (initialized) return encryptedPrefs
        synchronized(initLock) {
            if (initialized) return encryptedPrefs
            cleanupLegacyPlaintextStores()
            var prefs = createEncryptedPrefs(appContext)
            if (prefs == null) {
                Log.w(TAG, "EncryptedSharedPreferences init failed; attempting clean recovery")
                resetCorruptedEncryptedStore()
                prefs = createEncryptedPrefs(appContext)
            }
            encryptedPrefs = prefs
            encryptedFlag = prefs != null
            if (prefs == null) {
                Log.e(
                    TAG,
                    "Android Keystore unavailable after recovery; running fail-closed in volatile memory",
                )
            }
            initialized = true
            return prefs
        }
    }

    private fun cleanupLegacyPlaintextStores() {
        deletePrefsSafely(LEGACY_FALLBACK_PREFS_NAME)
        runCatching {
            val legacySessionFile = File(appContext.filesDir, LEGACY_RUST_SESSION_REL_PATH)
            if (legacySessionFile.exists()) {
                legacySessionFile.delete()
            }
        }.onFailure { t ->
            Log.w(TAG, "Unable to delete legacy plaintext Rust session cache", t)
        }
    }

    private fun resetCorruptedEncryptedStore() {
        deletePrefsSafely(ENCRYPTED_PREFS_NAME)
        runCatching {
            val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE_PROVIDER)
            keyStore.load(null)
            if (keyStore.containsAlias(MasterKey.DEFAULT_MASTER_KEY_ALIAS)) {
                keyStore.deleteEntry(MasterKey.DEFAULT_MASTER_KEY_ALIAS)
            }
        }.onFailure { t ->
            Log.w(TAG, "Unable to clear corrupted AndroidKeyStore master key alias", t)
        }
    }

    private fun deletePrefsSafely(name: String) {
        runCatching {
            appContext.deleteSharedPreferences(name)
        }.onFailure { t ->
            Log.w(TAG, "Unable to delete SharedPreferences '$name'", t)
        }
    }

    private fun createEncryptedPrefs(context: Context): SharedPreferences? {
        return try {
            val masterKey = MasterKey.Builder(context)
                .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
                .build()
            EncryptedSharedPreferences.create(
                context,
                ENCRYPTED_PREFS_NAME,
                masterKey,
                EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
                EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
            )
        } catch (t: Throwable) {
            Log.w(TAG, "EncryptedSharedPreferences initialization failed", t)
            null
        }
    }

    private fun readEncryptedString(prefs: SharedPreferences, key: String): String? {
        return try {
            prefs.getString(key, null)?.takeIf { it.isNotBlank() }
        } catch (t: Throwable) {
            downgradeToMemoryOnly("Failed reading encrypted key '$key'", t)
            when (key) {
                KEY_ACCESS_TOKEN -> memorySession?.accessToken?.takeIf { it.isNotBlank() }
                KEY_EMAIL -> memorySession?.email?.takeIf { it.isNotBlank() }
                KEY_USER_ID -> memorySession?.userId?.takeIf { it.isNotBlank() }
                KEY_DISPLAY_NAME -> memorySession?.displayName?.takeIf { it.isNotBlank() }
                KEY_SERVER_URL -> memorySession?.serverUrl?.takeIf { it.isNotBlank() }
                else -> null
            }
        }
    }

    private inline fun writeEncrypted(
        prefs: SharedPreferences,
        block: SharedPreferences.Editor.() -> Unit,
    ): Boolean {
        return try {
            val editor = prefs.edit()
            editor.block()
            editor.apply()
            true
        } catch (t: Throwable) {
            downgradeToMemoryOnly("Failed writing encrypted preferences", t)
            false
        }
    }

    private fun downgradeToMemoryOnly(reason: String, cause: Throwable) {
        Log.e(TAG, "$reason; failing closed to volatile memory only", cause)
        synchronized(initLock) {
            encryptedPrefs = null
            encryptedFlag = false
        }
    }

    private inline fun updateMemorySession(transform: (StoredAuthSession?) -> StoredAuthSession?) {
        synchronized(sessionLock) {
            memorySession = transform(memorySession)
        }
    }

    private fun emptyMemorySession(): StoredAuthSession = StoredAuthSession(
        accessToken = "",
        email = "",
        userId = "",
        displayName = "",
        serverUrl = "",
    )

    private fun hasAnyMetadata(session: StoredAuthSession): Boolean =
        session.email.isNotBlank() ||
            session.userId.isNotBlank() ||
            session.displayName.isNotBlank() ||
            session.serverUrl.isNotBlank()

    companion object {
        private const val TAG = "TokenStore"
        private const val ANDROID_KEYSTORE_PROVIDER = "AndroidKeyStore"
        private const val ENCRYPTED_PREFS_NAME = "telekin_secure_tokens"
        private const val LEGACY_FALLBACK_PREFS_NAME = "telekin_tokens_fallback"
        private const val LEGACY_RUST_SESSION_REL_PATH = "telekin_core/session.json"
        private const val DEVICE_META_PREFS_NAME = "telekin_device_meta"

        private const val KEY_ACCESS_TOKEN = "access_token"
        private const val KEY_EMAIL = "email"
        private const val KEY_USER_ID = "user_id"
        private const val KEY_DISPLAY_NAME = "display_name"
        private const val KEY_SERVER_URL = "server_url"
        private const val KEY_DEVICE_ID = "device_id"
    }
}
