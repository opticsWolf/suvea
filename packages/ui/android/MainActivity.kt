package dev.dioxus.main

import android.Manifest
import android.app.Activity
import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.util.Base64
import android.util.Log
import android.view.View
import android.view.WindowManager
import android.webkit.WebView
import androidx.annotation.Keep
import androidx.core.content.FileProvider
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.io.File
import java.security.KeyStore
import java.security.ProviderException
import java.security.UnrecoverableKeyException
import java.util.Arrays
import java.util.Calendar
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONArray
import org.json.JSONObject

typealias BuildConfig = dev.suvea.app.BuildConfig

class MainActivity : WryActivity() {
    private var webView: WebView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        // Before anything is drawn: no screenshots, no screen recording and an
        // empty preview in the app switcher.
        window.setFlags(
            WindowManager.LayoutParams.FLAG_SECURE,
            WindowManager.LayoutParams.FLAG_SECURE,
        )
        super.onCreate(savedInstanceState)
        Passing.clean(this)
        keepPhonesUpright(resources.configuration)
    }

    /**
     * There is no layout for phones on their side. Tablets, and foldables once
     * they are open, turn as the system says. 600 dp is Android's own limit
     * between the two.
     */
    private fun keepPhonesUpright(config: Configuration) {
        requestedOrientation =
            if (config.smallestScreenWidthDp < 600) ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
            else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }

    override fun onWebViewCreate(webView: WebView) {
        this.webView = webView
        // The page fills the whole screen and keeps clear of the system bars
        // itself (`--sat` / `--sab` in style.css). The keyboard and bars at the
        // side still make it smaller.
        WindowCompat.setDecorFitsSystemWindows(window, false)
        ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { _, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(),
            )
            val keyboard = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
            findViewById<View>(android.R.id.content).setPadding(bars.left, 0, bars.right, keyboard)
            val density = resources.displayMetrics.density
            val top = bars.top / density
            val bottom = if (keyboard > 0) 0f else bars.bottom / density
            webView.evaluateJavascript(
                "document.documentElement.style.setProperty('--sat','${top}px');" +
                    "document.documentElement.style.setProperty('--sab','${bottom}px')",
                null,
            )
            WindowInsetsCompat.CONSUMED
        }
    }

    /**
     * The window stays when phone settings change (see the manifest). The
     * WebView follows dark mode by itself, but reads the text size only once.
     */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        keepPhonesUpright(newConfig)
        webView?.settings?.textZoom = Math.round(newConfig.fontScale * 100)
    }

    /**
     * Clear bars over the page with icons that suit the theme, and its colour
     * behind the page (`system_bars_android.rs`). Called from Rust on another
     * thread once the page is there, but views may only change on the UI thread.
     */
    @Keep
    @Suppress("DEPRECATION")
    fun paintSystemBars(color: Int, darkIcons: Boolean) {
        runOnUiThread {
            window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS)
            window.decorView.setBackgroundColor(color)
            window.statusBarColor = Color.TRANSPARENT
            // Before Android 8 the navigation icons are always white.
            window.navigationBarColor =
                if (Build.VERSION.SDK_INT >= 26) Color.TRANSPARENT else 0x66000000
            WindowCompat.getInsetsController(window, window.decorView).apply {
                isAppearanceLightStatusBars = darkIcons
                isAppearanceLightNavigationBars = darkIcons
            }
            // The page can only take the sizes of the bars from now on.
            ViewCompat.requestApplyInsets(window.decorView)
        }
    }

    override fun onStop() {
        BiometricHelper.cancelActive()
        super.onStop()
    }
}

/**
 * Result returned to Rust over JNI (`biometric_android.rs`).
 * When [status] is [BiometricHelper.STATUS_OK], [data] holds either the sealed
 * blob (`wrap`) or the decrypted MEK bytes (`unwrap`, wiped immediately by Rust).
 */
@Keep
class BiometricResult(
    @JvmField val status: Int,
    @JvmField val data: ByteArray?,
)

/**
 * Android framework biometric key helper (`android.hardware.biometrics`, API 28+).
 *
 * Keeps the Keystore AES-256-GCM key bound to strong biometrics (Class 3) with
 * per-use authentication via [BiometricPrompt.CryptoObject] and invalidation on
 * new biometric enrollment. Never accepts weak biometrics or the phone PIN.
 *
 * Uses the framework API directly so no extra AndroidX dependency is needed.
 */
@Keep
object BiometricHelper {
    private const val PROVIDER = "AndroidKeyStore"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val IV_LEN = 12
    private const val TAG_BITS = 128

    // Availability codes returned by availability().
    const val AVAIL_UNAVAILABLE = 0
    const val AVAIL_FINGERPRINT = 1
    const val AVAIL_FACE = 2
    const val AVAIL_GENERIC = 3
    const val NOT_ENROLLED_FINGERPRINT = 11
    const val NOT_ENROLLED_FACE = 12
    const val NOT_ENROLLED_GENERIC = 13

    // Operation status codes in BiometricResult.status.
    const val STATUS_OK = 0
    const val STATUS_CANCELLED = 1
    const val STATUS_INVALIDATED = 2
    const val STATUS_KEY_MISSING = 3
    const val STATUS_LOCKOUT = 4
    const val STATUS_NOT_ENROLLED = 5
    const val STATUS_UNAVAILABLE = 6
    const val STATUS_FAILED = 7

    private val activeCancellation = AtomicReference<CancellationSignal?>(null)

    @JvmStatic
    fun cancelActive() {
        activeCancellation.getAndSet(null)?.cancel()
    }

    @JvmStatic
    fun availability(activity: Activity): Int {
        if (Build.VERSION.SDK_INT < 28) {
            return AVAIL_UNAVAILABLE
        }
        val pm = activity.packageManager
        val hasFp = pm.hasSystemFeature(PackageManager.FEATURE_FINGERPRINT)
        val hasFace = Build.VERSION.SDK_INT >= 29 && pm.hasSystemFeature(PackageManager.FEATURE_FACE)
        val hasIris = Build.VERSION.SDK_INT >= 29 && pm.hasSystemFeature(PackageManager.FEATURE_IRIS)
        val kind = when {
            hasFp && !hasFace && !hasIris -> AVAIL_FINGERPRINT
            !hasFp && hasFace && !hasIris -> AVAIL_FACE
            else -> AVAIL_GENERIC
        }

        if (Build.VERSION.SDK_INT >= 30) {
            val bm = activity.getSystemService(BiometricManager::class.java) ?: return AVAIL_UNAVAILABLE
            return when (bm.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)) {
                BiometricManager.BIOMETRIC_SUCCESS -> kind
                BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> 10 + kind
                else -> AVAIL_UNAVAILABLE
            }
        }
        if (Build.VERSION.SDK_INT == 29) {
            val bm = activity.getSystemService(BiometricManager::class.java) ?: return AVAIL_UNAVAILABLE
            @Suppress("DEPRECATION")
            return when (bm.canAuthenticate()) {
                BiometricManager.BIOMETRIC_SUCCESS -> kind
                BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> 10 + kind
                else -> AVAIL_UNAVAILABLE
            }
        }
        // API 28: BiometricPrompt exists, BiometricManager was added in API 29.
        @Suppress("DEPRECATION")
        val fm = activity.getSystemService(android.hardware.fingerprint.FingerprintManager::class.java)
            ?: return AVAIL_UNAVAILABLE
        @Suppress("DEPRECATION")
        if (!fm.isHardwareDetected) {
            return AVAIL_UNAVAILABLE
        }
        @Suppress("DEPRECATION")
        return if (fm.hasEnrolledFingerprints()) AVAIL_FINGERPRINT else NOT_ENROLLED_FINGERPRINT
    }

    @JvmStatic
    fun deleteKey(alias: String) {
        try {
            val ks = KeyStore.getInstance(PROVIDER)
            ks.load(null)
            ks.deleteEntry(alias)
        } catch (_: Throwable) {
            // Best effort.
        }
    }

    @JvmStatic
    fun wrap(
        activity: Activity,
        alias: String,
        secret: ByteArray,
        title: String,
        subtitle: String,
        cancelText: String,
    ): BiometricResult {
        try {
            if (Build.VERSION.SDK_INT < 28) {
                return BiometricResult(STATUS_UNAVAILABLE, null)
            }
            val key = try {
                generateBiometricKey(alias)
            } catch (_: Throwable) {
                return BiometricResult(STATUS_FAILED, null)
            }
            val cipher = try {
                Cipher.getInstance(TRANSFORMATION).also { it.init(Cipher.ENCRYPT_MODE, key) }
            } catch (_: KeyPermanentlyInvalidatedException) {
                deleteKey(alias)
                return BiometricResult(STATUS_INVALIDATED, null)
            } catch (_: Throwable) {
                deleteKey(alias)
                return BiometricResult(STATUS_FAILED, null)
            }

            val result = promptWithCrypto(activity, cipher, title, subtitle, cancelText) { authed ->
                val iv = authed.iv
                if (iv == null || iv.size != IV_LEN) {
                    BiometricResult(STATUS_FAILED, null)
                } else {
                    val ct = authed.doFinal(secret)
                    val sealed = ByteArray(iv.size + ct.size)
                    System.arraycopy(iv, 0, sealed, 0, iv.size)
                    System.arraycopy(ct, 0, sealed, iv.size, ct.size)
                    BiometricResult(STATUS_OK, sealed)
                }
            }
            if (result.status != STATUS_OK) {
                deleteKey(alias)
            }
            return result
        } finally {
            Arrays.fill(secret, 0.toByte())
        }
    }

    @JvmStatic
    fun unwrap(
        activity: Activity,
        alias: String,
        sealed: ByteArray,
        title: String,
        subtitle: String,
        cancelText: String,
    ): BiometricResult {
        if (Build.VERSION.SDK_INT < 28) {
            return BiometricResult(STATUS_UNAVAILABLE, null)
        }
        if (sealed.size <= IV_LEN) {
            return BiometricResult(STATUS_FAILED, null)
        }
        val key = try {
            val ks = KeyStore.getInstance(PROVIDER)
            ks.load(null)
            ks.getKey(alias, null)
        } catch (_: UnrecoverableKeyException) {
            return BiometricResult(STATUS_KEY_MISSING, null)
        } catch (_: Throwable) {
            return BiometricResult(STATUS_FAILED, null)
        } ?: return BiometricResult(STATUS_KEY_MISSING, null)

        val iv = sealed.copyOfRange(0, IV_LEN)
        val ciphertext = sealed.copyOfRange(IV_LEN, sealed.size)
        val cipher = try {
            Cipher.getInstance(TRANSFORMATION).also {
                it.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, iv))
            }
        } catch (_: KeyPermanentlyInvalidatedException) {
            return BiometricResult(STATUS_INVALIDATED, null)
        } catch (_: Throwable) {
            return BiometricResult(STATUS_FAILED, null)
        }

        return promptWithCrypto(activity, cipher, title, subtitle, cancelText) { authed ->
            val plain = authed.doFinal(ciphertext)
            BiometricResult(STATUS_OK, plain)
        }
    }

    private fun generateBiometricKey(alias: String): SecretKey {
        if (Build.VERSION.SDK_INT >= 28) {
            try {
                return generateWithSpec(buildKeySpec(alias, strongBox = true))
            } catch (_: StrongBoxUnavailableException) {
                // Fall back to regular hardware-backed TEE storage.
            } catch (_: ProviderException) {
                // Some devices throw ProviderException when StrongBox cannot create the key.
            }
        }
        return generateWithSpec(buildKeySpec(alias, strongBox = false))
    }

    private fun buildKeySpec(alias: String, strongBox: Boolean): KeyGenParameterSpec {
        val builder = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)

        if (Build.VERSION.SDK_INT >= 30) {
            builder.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION")
            builder.setUserAuthenticationValidityDurationSeconds(-1)
        }
        if (strongBox && Build.VERSION.SDK_INT >= 28) {
            builder.setIsStrongBoxBacked(true)
        }
        return builder.build()
    }

    private fun generateWithSpec(spec: KeyGenParameterSpec): SecretKey {
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER)
        generator.init(spec)
        return generator.generateKey()
    }

    private fun promptWithCrypto(
        activity: Activity,
        cipher: Cipher,
        title: String,
        subtitle: String,
        cancelText: String,
        onAuthedCipher: (Cipher) -> BiometricResult,
    ): BiometricResult {
        if (Build.VERSION.SDK_INT < 28) {
            return BiometricResult(STATUS_UNAVAILABLE, null)
        }
        if (activity.isFinishing || activity.isDestroyed) {
            return BiometricResult(STATUS_CANCELLED, null)
        }

        val latch = CountDownLatch(1)
        val finished = AtomicBoolean(false)
        val out = AtomicReference(BiometricResult(STATUS_FAILED, null))
        val cancelSignal = CancellationSignal()

        fun finish(res: BiometricResult) {
            if (finished.compareAndSet(false, true)) {
                activeCancellation.compareAndSet(cancelSignal, null)
                out.set(res)
                latch.countDown()
            }
        }

        activeCancellation.getAndSet(cancelSignal)?.cancel()

        activity.runOnUiThread {
            if (activity.isFinishing || activity.isDestroyed) {
                finish(BiometricResult(STATUS_CANCELLED, null))
                return@runOnUiThread
            }
            try {
                val executor = activity.mainExecutor
                val builder = BiometricPrompt.Builder(activity)
                    .setTitle(title)
                    .setNegativeButton(cancelText, executor) { _, _ ->
                        finish(BiometricResult(STATUS_CANCELLED, null))
                    }
                if (subtitle.isNotEmpty()) {
                    builder.setSubtitle(subtitle)
                }
                if (Build.VERSION.SDK_INT >= 30) {
                    builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
                }
                val prompt = builder.build()
                val callback = object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        val authed = result.cryptoObject?.cipher
                        if (authed == null) {
                            finish(BiometricResult(STATUS_FAILED, null))
                            return
                        }
                        try {
                            finish(onAuthedCipher(authed))
                        } catch (_: Throwable) {
                            finish(BiometricResult(STATUS_FAILED, null))
                        }
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        val status = when (errorCode) {
                            BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED,
                            BiometricPrompt.BIOMETRIC_ERROR_CANCELED -> STATUS_CANCELLED
                            BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT,
                            BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT_PERMANENT -> STATUS_LOCKOUT
                            BiometricPrompt.BIOMETRIC_ERROR_NO_BIOMETRICS -> STATUS_NOT_ENROLLED
                            BiometricPrompt.BIOMETRIC_ERROR_HW_NOT_PRESENT,
                            BiometricPrompt.BIOMETRIC_ERROR_HW_UNAVAILABLE,
                            BiometricPrompt.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED -> STATUS_UNAVAILABLE
                            else -> STATUS_FAILED
                        }
                        finish(BiometricResult(status, null))
                    }

                    override fun onAuthenticationFailed() {
                        // Single unrecognized touch/face: keep the prompt open for another try.
                    }
                }
                prompt.authenticate(
                    BiometricPrompt.CryptoObject(cipher),
                    cancelSignal,
                    executor,
                    callback,
                )
            } catch (_: Throwable) {
                finish(BiometricResult(STATUS_FAILED, null))
            }
        }

        try {
            latch.await()
        } catch (_: InterruptedException) {
            cancelSignal.cancel()
            Thread.currentThread().interrupt()
            return BiometricResult(STATUS_CANCELLED, null)
        }
        return out.get()
    }
}

/**
 * Reminders that Android shows by itself, also while Süvea is closed or locked.
 * `notify_android.rs` replaces the whole list whenever it may have changed.
 *
 * The list holds times and one neutral text, never what a reminder is about. It
 * is encrypted with a key that never leaves the phone and that needs no unlock,
 * because the app is closed when the list is read.
 */
@Keep
object Reminders {
    private const val TAG = "Suvea"
    private const val FILE = "reminders"
    private const val ENTRY = "list"
    private const val KEY = "suvea-reminders"
    private const val CHANNEL = "svea_reminders"
    private const val NOTIFICATION = 1

    /** Times as `2026-09-08T09:00`, separated by commas, oldest first. Empty: none. */
    @JvmStatic
    @Synchronized
    fun schedule(context: Context, times: String, text: String, channel: String): Boolean =
        try {
            val list = JSONObject()
                .put("times", JSONArray(times.split(",").filter { it.isNotEmpty() }))
                .put("text", text)
                .put("channel", channel)
            keep(context, list)
            true
        } catch (e: Exception) {
            Log.w(TAG, "reminders not scheduled: ${e.javaClass.simpleName}")
            false
        }

    /** Whether Android shows our notifications: the app and the channel are on. */
    @JvmStatic
    fun allowed(context: Context): Boolean {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (!mayNotify(context) || !manager.areNotificationsEnabled()) return false
        if (Build.VERSION.SDK_INT < 26) return true
        val channel = manager.getNotificationChannel(CHANNEL) ?: return true
        return channel.importance != NotificationManager.IMPORTANCE_NONE
    }

    @JvmStatic
    fun askPermission(activity: Activity) {
        if (Build.VERSION.SDK_INT >= 33 && !mayNotify(activity)) {
            activity.runOnUiThread {
                activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 0)
            }
        }
    }

    /**
     * Show what is due and set the next alarm. Runs when the alarm goes off,
     * after a restart or an update, and when the clock or time zone changes. A
     * reminder missed because the phone was off still comes on the same day.
     */
    @Synchronized
    fun update(context: Context) {
        try {
            val list = read(context) ?: return
            val now = System.currentTimeMillis()
            val (due, coming) = times(list).partition { millis(it) <= now }
            if (due.any { endOfDay(it) > now }) show(context, list)
            keep(context, list.put("times", JSONArray(coming)))
        } catch (e: Exception) {
            Log.w(TAG, "reminders not updated: ${e.javaClass.simpleName}")
        }
    }

    private fun times(list: JSONObject): List<String> {
        val times = list.getJSONArray("times")
        return List(times.length()) { times.getString(it) }
    }

    private fun millis(time: String): Long {
        val (year, month, date, hour, minute) = time.split("-", "T", ":").map { it.toInt() }
        return Calendar.getInstance().apply {
            clear()
            set(year, month - 1, date, hour, minute)
        }.timeInMillis
    }

    private fun endOfDay(time: String): Long = millis(time.substringBefore("T") + "T24:00")

    /** Save the list and set the alarm for its first time. */
    private fun keep(context: Context, list: JSONObject) {
        val alarms = context.getSystemService(AlarmManager::class.java)
        val alarm = PendingIntent.getBroadcast(
            context,
            0,
            Intent(context, ReminderReceiver::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val file = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)
        val next = times(list).firstOrNull()
        if (next == null) {
            alarms.cancel(alarm)
            file.edit().clear().commit()
            return
        }
        // Written at once: the app may end right after this.
        check(file.edit().putString(ENTRY, seal(list.toString())).commit())
        // Android may deliver it somewhat later. Exact alarms would need a
        // special permission.
        alarms.setAndAllowWhileIdle(
            AlarmManager.RTC_WAKEUP,
            millis(next),
            alarm,
        )
    }

    private fun read(context: Context): JSONObject? {
        val file = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)
        return file.getString(ENTRY, null)?.let { JSONObject(open(it)) }
    }

    private fun mayNotify(context: Context): Boolean =
        Build.VERSION.SDK_INT < 33 ||
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED

    private fun show(context: Context, list: JSONObject) {
        if (!mayNotify(context)) return
        val manager = context.getSystemService(NotificationManager::class.java)
        val builder = if (Build.VERSION.SDK_INT >= 26) {
            manager.createNotificationChannel(
                NotificationChannel(
                    CHANNEL,
                    list.getString("channel"),
                    NotificationManager.IMPORTANCE_DEFAULT,
                ),
            )
            Notification.Builder(context, CHANNEL)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(context)
        }
        // By name: the resource class belongs to the app id, which differs in
        // test builds.
        val icon = context.resources.getIdentifier("ic_notification", "drawable", context.packageName)
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
            PendingIntent.getActivity(context, 0, it, PendingIntent.FLAG_IMMUTABLE)
        }
        manager.notify(
            NOTIFICATION,
            builder
                .setSmallIcon(if (icon != 0) icon else android.R.drawable.ic_dialog_info)
                .setContentTitle("Süvea")
                .setContentText(list.getString("text"))
                .setContentIntent(open)
                .setAutoCancel(true)
                .build(),
        )
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(KEY, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(
                KEY,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    private fun seal(text: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        return Base64.encodeToString(cipher.iv + cipher.doFinal(text.toByteArray()), Base64.NO_WRAP)
    }

    private fun open(sealed: String): String {
        val bytes = Base64.decode(sealed, Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes, 0, 12))
        return String(cipher.doFinal(bytes, 12, bytes.size - 12))
    }
}

/**
 * Hands the doctor's report to another app and opens the phone (`send.rs`).
 * Süvea itself never sends or calls.
 */
@Keep
object Passing {
    private const val TAG = "Suvea"

    /** The only folder other apps may read from, see `suvea_files.xml`. */
    private fun folder(context: Context) = File(context.cacheDir, "passing")

    /**
     * The other app reads the file at some later time, so it stays until the
     * next one or the next start.
     */
    @JvmStatic
    fun clean(context: Context) {
        folder(context).deleteRecursively()
    }

    /** With an address straight to the mail app, else the user picks an app. */
    @JvmStatic
    fun send(
        activity: Activity,
        bytes: ByteArray,
        name: String,
        to: String,
        subject: String,
        body: String,
    ): Boolean =
        try {
            clean(activity)
            val file = File(folder(activity).apply { mkdirs() }, name)
            file.writeBytes(bytes)
            val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.files", file)
            val intent = Intent(Intent.ACTION_SEND).apply {
                type = "application/pdf"
                putExtra(Intent.EXTRA_STREAM, uri)
                clipData = ClipData.newRawUri(null, uri)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            if (to.isEmpty() || !email(activity, intent, to, subject, body)) {
                activity.startActivity(Intent.createChooser(intent, null))
            }
            true
        } catch (e: Exception) {
            Log.w(TAG, "report not passed on: ${e.javaClass.simpleName}")
            false
        }

    /** `false` without a mail app. */
    private fun email(
        activity: Activity,
        intent: Intent,
        to: String,
        subject: String,
        body: String,
    ): Boolean {
        intent.putExtra(Intent.EXTRA_EMAIL, arrayOf(to))
        intent.putExtra(Intent.EXTRA_SUBJECT, subject)
        intent.putExtra(Intent.EXTRA_TEXT, body)
        return try {
            // The selector leaves only mail apps.
            val mail = Intent(intent)
            mail.selector = Intent(Intent.ACTION_SENDTO, Uri.parse("mailto:"))
            activity.startActivity(mail)
            true
        } catch (_: ActivityNotFoundException) {
            false
        }
    }

    /** The number is typed in, the user starts the call. */
    @JvmStatic
    fun dial(activity: Activity, number: String): Boolean =
        try {
            activity.startActivity(Intent(Intent.ACTION_DIAL, Uri.fromParts("tel", number, null)))
            true
        } catch (_: ActivityNotFoundException) {
            false
        }
}

/** Woken by the alarm and by the system events in the manifest. */
class ReminderReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = Reminders.update(context)
}
