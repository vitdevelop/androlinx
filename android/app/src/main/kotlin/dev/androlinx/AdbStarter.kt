package dev.androlinx

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import android.util.Log
import io.github.muntashirakon.adb.AbsAdbConnectionManager
import io.github.muntashirakon.adb.AdbPairingRequiredException
import io.github.muntashirakon.adb.android.AdbMdns
import org.bouncycastle.asn1.ASN1Integer
import org.bouncycastle.asn1.DERBitString
import org.bouncycastle.asn1.DERNull
import org.bouncycastle.asn1.DERSequence
import org.bouncycastle.asn1.pkcs.PKCSObjectIdentifiers
import org.bouncycastle.asn1.x500.X500Name
import org.bouncycastle.asn1.x509.AlgorithmIdentifier
import org.bouncycastle.asn1.x509.SubjectPublicKeyInfo
import org.bouncycastle.asn1.x509.Time
import org.bouncycastle.asn1.x509.V3TBSCertificateGenerator
import java.io.File
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.PrivateKey
import java.security.Signature
import java.security.cert.Certificate
import java.security.cert.CertificateFactory
import java.security.spec.PKCS8EncodedKeySpec
import java.util.Date
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/**
 * Starts the shell helper from the phone itself, without a computer.
 *
 * The helper has to run as the adb shell user. This class is an adb client
 * that talks to the phone's own Wireless debugging: it is paired once with
 * the code Android shows in Developer options, and from then on connects to
 * the local adb daemon and runs the same command a computer would.
 *
 * The first successful start also lets the app switch Wireless debugging on
 * by itself (WRITE_SECURE_SETTINGS), so the helper comes back after a reboot
 * once the phone is on a Wi-Fi network where Wireless debugging was allowed.
 */
class AdbStarter(private val e: Engine) {
    private val ctx get() = e.ctx
    private val nm = ctx.getSystemService(NotificationManager::class.java)
    private val busy = AtomicBoolean(false)
    private var mdns: AdbMdns? = null
    @Volatile private var pairPort = 0
    private var lastAuto = 0L

    /** What is going on, for the screen. Null when there is nothing to say. */
    @Volatile var status: String? = null
        private set
    @Volatile var working = false
        private set
    /** Waiting for the user to open the pairing dialog or type its code. */
    @Volatile var pairing = false
        private set

    val paired: Boolean get() = e.prefs.getBoolean(PREF_PAIRED, false)
    private val canSwitchWireless get() = e.hasPermission(Manifest.permission.WRITE_SECURE_SETTINGS)

    init {
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Helper setup", NotificationManager.IMPORTANCE_HIGH))
    }

    private fun say(s: String?, work: Boolean = false) {
        status = s
        working = work
        if (s != null) Log.i(TAG, "helper start: $s")
        e.changed()
    }

    // ---- adb identity ----------------------------------------------------

    private class Manager(private val key: PrivateKey, private val cert: Certificate) : AbsAdbConnectionManager() {
        override fun getPrivateKey() = key
        override fun getCertificate() = cert
        override fun getDeviceName() = "AndroLinx"
    }

    /** The key Android's adb daemon remembers after pairing; made on first use. */
    private fun manager(): Manager {
        val keyFile = File(ctx.filesDir, "adb_key.pk8")
        val certFile = File(ctx.filesDir, "adb_cert.der")
        if (!keyFile.exists() || !certFile.exists()) {
            val kp = KeyPairGenerator.getInstance("RSA").apply { initialize(2048) }.generateKeyPair()
            val alg = AlgorithmIdentifier(PKCSObjectIdentifiers.sha256WithRSAEncryption, DERNull.INSTANCE)
            val name = X500Name("CN=AndroLinx")
            val tbs = V3TBSCertificateGenerator().apply {
                setSerialNumber(ASN1Integer(1))
                setIssuer(name)
                setSubject(name)
                setStartDate(Time(Date(System.currentTimeMillis() - 86_400_000L)))
                setEndDate(Time(Date(System.currentTimeMillis() + 30L * 365 * 86_400_000L)))
                setSubjectPublicKeyInfo(SubjectPublicKeyInfo.getInstance(kp.public.encoded))
                setSignature(alg)
            }.generateTBSCertificate()
            val sig = Signature.getInstance("SHA256withRSA").apply {
                initSign(kp.private)
                update(tbs.getEncoded("DER"))
            }.sign()
            certFile.writeBytes(DERSequence(arrayOf(tbs, alg, DERBitString(sig))).getEncoded("DER"))
            keyFile.writeBytes(kp.private.encoded)
            e.prefs.edit().putBoolean(PREF_PAIRED, false).apply()
        }
        val key = KeyFactory.getInstance("RSA").generatePrivate(PKCS8EncodedKeySpec(keyFile.readBytes()))
        val cert = CertificateFactory.getInstance("X.509").generateCertificate(certFile.inputStream())
        return Manager(key, cert).apply {
            setApi(Build.VERSION.SDK_INT)
            setHostAddress("127.0.0.1")
            setTimeout(10, TimeUnit.SECONDS)
        }
    }

    // ---- pairing ---------------------------------------------------------

    /**
     * Waits for the pairing dialog of Wireless debugging to open. The code
     * cannot be typed in this app: Android closes that dialog as soon as
     * Settings leaves the screen, so it is asked for in a notification.
     */
    @Synchronized
    fun beginPairing() {
        cancelPairing()
        pairing = true
        pairPort = 0
        say("Waiting for the pairing code in Settings…", true)
        notifyPairing(false)
        mdns = AdbMdns(ctx, AdbMdns.SERVICE_TYPE_TLS_PAIRING) { _, port ->
            if (port > 0 && pairing) {
                pairPort = port
                notifyPairing(true)
            }
        }.also { it.start() }
    }

    @Synchronized
    fun cancelPairing() {
        runCatching { mdns?.stop() }
        mdns = null
        nm.cancel(NOTIFICATION_ID)
        if (pairing) {
            pairing = false
            say(null)
        }
    }

    private fun notifyPairing(found: Boolean) {
        val cancel = PendingIntent.getService(
            ctx, 11, Intent(ctx, SyncService::class.java).setAction(SyncService.ACT_ADB_CANCEL), PendingIntent.FLAG_IMMUTABLE,
        )
        val b = Notification.Builder(ctx, CHANNEL).setSmallIcon(R.drawable.ic_stat).setOngoing(true).setOnlyAlertOnce(!found)
            .addAction(Notification.Action.Builder(null, "Cancel", cancel).build())
        if (found) {
            val reply = PendingIntent.getService(
                ctx, 10, Intent(ctx, SyncService::class.java).setAction(SyncService.ACT_ADB_CODE),
                PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            val input = RemoteInput.Builder("code").setLabel("6-digit pairing code").build()
            b.setContentTitle("Enter the pairing code")
                .setContentText("Type the Wi-Fi pairing code that Settings is showing.")
                .addAction(Notification.Action.Builder(null, "Enter code", reply).addRemoteInput(input).build())
        } else {
            b.setContentTitle("Set up the helper")
                .setContentText("In Wireless debugging, tap \"Pair device with pairing code\".")
        }
        runCatching { nm.notify(NOTIFICATION_ID, b.build()) }
    }

    fun pairWith(code: String) {
        val digits = code.filter { it.isDigit() }
        val port = pairPort
        if (port == 0 || digits.length != 6) {
            say("That is not a 6-digit pairing code. Try again.")
            if (pairing) notifyPairing(port != 0)
            return
        }
        thread(name = "adb-pair", isDaemon = true) {
            say("Pairing…", true)
            val ok = try {
                manager().use { it.pair("127.0.0.1", port, digits) }
            } catch (ex: Exception) {
                Log.w(TAG, "adb pairing: $ex")
                false
            }
            if (ok) {
                e.prefs.edit().putBoolean(PREF_PAIRED, true).apply()
                synchronized(this) {
                    pairing = false
                    runCatching { mdns?.stop() }
                    mdns = null
                }
                nm.cancel(NOTIFICATION_ID)
                start()
            } else {
                say("Pairing failed. Check the code and try again.")
                if (pairing) notifyPairing(true)
            }
        }
    }

    // ---- starting the helper --------------------------------------------

    private fun wirelessOn(): Boolean = Settings.Global.getInt(ctx.contentResolver, "adb_wifi_enabled", 0) == 1

    /** Starts the helper now. Reports progress through [status]. */
    fun start() {
        if (!busy.compareAndSet(false, true)) return
        thread(name = "adb-start", isDaemon = true) {
            try {
                run()
            } catch (ex: AdbPairingRequiredException) {
                e.prefs.edit().putBoolean(PREF_PAIRED, false).apply()
                say("This phone no longer accepts the pairing. Pair again.")
            } catch (ex: Exception) {
                Log.w(TAG, "helper start: $ex")
                say("Could not start the helper: ${ex.message ?: ex.javaClass.simpleName}")
            } finally {
                busy.set(false)
            }
        }
    }

    private fun run() {
        if (e.helper.connected) return say(null)
        say("Starting the helper…", true)
        var switched = false
        if (!wirelessOn()) {
            if (!canSwitchWireless) return say("Turn on Wireless debugging in Developer options, then try again.")
            Settings.Global.putInt(ctx.contentResolver, "adb_enabled", 1)
            Settings.Global.putInt(ctx.contentResolver, "adb_wifi_enabled", 1)
            switched = true
            // Android refuses on a Wi-Fi network where it was never allowed, and without Wi-Fi.
            Thread.sleep(1500)
            if (!wirelessOn()) return say("Wireless debugging needs a Wi-Fi network where you have allowed it once.")
        }
        try {
            manager().use { m ->
                if (!m.connectTls(ctx, 15_000)) return say("Could not reach Wireless debugging on this phone.")
                val apk = ctx.applicationInfo.sourceDir
                val pkg = ctx.packageName
                val script = "pm grant $pkg android.permission.WRITE_SECURE_SETTINGS; " +
                    "cmd appops set $pkg MANAGE_ONGOING_CALLS allow; " +
                    // The class name is split so that pgrep does not match this very command line.
                    "M=Main; pgrep -f 'dev.androlinx.helper.[M]ain' >/dev/null || " +
                    "(CLASSPATH='$apk' setsid app_process / dev.androlinx.helper.\$M >/dev/null 2>&1 </dev/null &); " +
                    "sleep 1; echo started"
                m.openStream("shell:$script").use { s ->
                    val out = s.openInputStream().bufferedReader().readText()
                    Log.i(TAG, "helper start output: ${out.trim()}")
                }
            }
        } finally {
            // Leave Wireless debugging the way it was found.
            if (switched) runCatching { Settings.Global.putInt(ctx.contentResolver, "adb_wifi_enabled", 0) }
        }
        for (i in 0 until 20) {
            if (e.helper.connected) return say(null)
            Thread.sleep(500)
        }
        say("The helper was started but has not connected yet.")
    }

    /**
     * Called now and then (service start, network back, helper lost): brings
     * the helper back by itself when that can work without the user.
     */
    fun auto() {
        if (!paired || pairing || e.helper.connected || !e.provider.hasSim) return
        if (!wirelessOn() && !canSwitchWireless) return
        val now = android.os.SystemClock.elapsedRealtime()
        if (lastAuto != 0L && now - lastAuto < 60_000) return
        lastAuto = now
        start()
    }

    companion object {
        const val PREF_PAIRED = "adb_paired"
        const val CHANNEL = "setup"
        const val NOTIFICATION_ID = 3

        /** Opens the Developer options, where Wireless debugging is. */
        fun openDeveloperOptions(ctx: Context): Boolean = try {
            ctx.startActivity(Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            true
        } catch (ex: Exception) {
            false
        }
    }
}
