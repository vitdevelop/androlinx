package dev.androlinx

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.IBinder
import android.os.PowerManager
import android.util.Log

/**
 * Foreground service that keeps the process (and with it the [Engine]) alive.
 * Also the entry point for the shell helper's announcement and for the
 * buttons of the call notification.
 */
class SyncService : Service() {
    private val e get() = App.engine
    private val onChange: () -> Unit = { updateNotification() }
    private var microphone = false
    private var wifi: WifiManager.WifiLock? = null
    private var cpu: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CH_STATUS, "Connection status", NotificationManager.IMPORTANCE_MIN))
        foreground()
        if (App.exited(this)) return
        e.addListener(onChange)
        // Without it the Wi-Fi radio dozes while the screen is off and paired
        // devices cannot reach this one: no calls placed, no audio in time.
        @Suppress("DEPRECATION")
        wifi = runCatching {
            getSystemService(WifiManager::class.java).createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "androlinx").apply {
                setReferenceCounted(false)
            }
        }.getOrNull()
        // The Wi-Fi lock alone is not enough: seconds after the screen goes
        // off the phone suspends and stops answering on the network at all
        // (seen on a Pixel 9 Pro). Keeping the processor awake is what keeps
        // the connections to the paired devices alive.
        cpu = runCatching {
            getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "androlinx:reachable").apply {
                setReferenceCounted(false)
            }
        }.getOrNull()
        registerReceiver(power, android.content.IntentFilter().apply {
            addAction(Intent.ACTION_POWER_CONNECTED)
            addAction(Intent.ACTION_POWER_DISCONNECTED)
        })
        updateWifiLock()
        // Bring the helper back without a computer when that is set up: after
        // a start of the app (a reboot), and when Wi-Fi returns.
        handler.postDelayed({ e.adb.auto() }, 10_000)
        runCatching {
            getSystemService(android.net.ConnectivityManager::class.java).registerDefaultNetworkCallback(object : android.net.ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: android.net.Network) {
                    handler.postDelayed({ e.adb.auto() }, 5_000)
                }
            })
        }
    }

    private val handler = android.os.Handler(android.os.Looper.getMainLooper())
    private val recheck = Runnable { updateWifiLock() }
    private var lastConnected = 0L
    private val power = object : android.content.BroadcastReceiver() {
        override fun onReceive(c: Context?, i: Intent?) = updateWifiLock()
    }

    /**
     * Holds or releases the locks that keep this device reachable with the
     * screen off, by the user's choices: always, while a paired device is
     * connected (and a few minutes after, so a short drop does not end it),
     * while charging.
     */
    private fun updateWifiLock() {
        val peers = e.peers()
        val now = android.os.SystemClock.elapsedRealtime()
        if (peers.any { it.connected }) lastConnected = now
        val recently = lastConnected != 0L && now - lastConnected < GRACE_MS
        val charging = getSystemService(android.os.BatteryManager::class.java).isCharging
        val p = e.prefs
        val want = peers.isNotEmpty() && (
            p.getBoolean(PREF_ALWAYS, false) ||
                (p.getBoolean(PREF_CONNECTED, true) && recently) ||
                (p.getBoolean(PREF_CHARGING, true) && charging)
            )
        wifi?.let { w -> runCatching { if (want && !w.isHeld) w.acquire() else if (!want && w.isHeld) w.release() } }
        cpu?.let { c -> runCatching { if (want && !c.isHeld) c.acquire() else if (!want && c.isHeld) c.release() } }
        // Look again when the grace period may have run out.
        handler.removeCallbacks(recheck)
        if (want && recently && !peers.any { it.connected }) handler.postDelayed(recheck, GRACE_MS - (now - lastConnected) + 1000)
    }

    override fun onDestroy() {
        e.removeListener(onChange)
        runCatching { unregisterReceiver(power) }
        handler.removeCallbacks(recheck)
        runCatching { wifi?.takeIf { it.isHeld }?.release() }
        runCatching { cpu?.takeIf { it.isHeld }?.release() }
        super.onDestroy()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACT_EXIT) {
            App.exit(this)
            return START_NOT_STICKY
        }
        if (App.exited(this)) {
            // Started by the helper, the system or a restart while the app is
            // exited: tell the helper to wait, and go away again.
            val port = intent?.getIntExtra("helper_port", 0) ?: 0
            val token = intent?.getStringExtra("helper_token")
            if (port > 0 && !token.isNullOrEmpty()) e.helper.park(port, token)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        when (intent?.action) {
            ACT_SMS_REPLY -> {
                val text = RemoteInput.getResultsFromIntent(intent)?.getCharSequence("text")?.toString()
                val to = intent.getStringExtra("to")
                if (!text.isNullOrBlank() && !to.isNullOrEmpty()) e.messages.reply(to, text)
            }
            ACT_REJECT -> intent.getStringExtra("peer")?.let { e.client.reject(it) }
            ACT_HANGUP -> intent.getStringExtra("peer")?.let { e.client.hangup(it) }
            ACT_MUTE -> e.client.setMuted(!e.client.muted)
            ACT_HOLD -> e.client.current()?.let { c -> e.client.act(c, if (c.state == "held") "unhold" else "hold") }
            ACT_ADB_CODE -> RemoteInput.getResultsFromIntent(intent)?.getCharSequence("code")?.toString()?.let { e.adb.pairWith(it) }
            ACT_ADB_CANCEL -> e.adb.cancelPairing()
            ACT_MIC -> {
                microphone = intent.getBooleanExtra("on", false)
                foreground()
            }
        }
        val port = intent?.getIntExtra("helper_port", 0) ?: 0
        val token = intent?.getStringExtra("helper_token")
        if (port > 0 && !token.isNullOrEmpty()) e.helper.attach(port, token)
        return START_STICKY
    }

    private fun foreground() {
        val type = ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE or
            (if (microphone) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0)
        try {
            startForeground(NOTIFICATION_ID, statusNotification(), type)
        } catch (ex: Exception) {
            Log.w(TAG, "cannot enter foreground with type $type: $ex")
            if (microphone) {
                microphone = false
                runCatching { startForeground(NOTIFICATION_ID, statusNotification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE) }
            }
        }
    }

    private fun statusNotification(): Notification {
        val n = e.peers().count { it.connected }
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val clip = PendingIntent.getActivity(
            this, 1, Intent(this, ClipActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE,
        )
        val text = when {
            n == 0 -> "No devices connected"
            n == 1 -> "Connected to 1 device"
            else -> "Connected to $n devices"
        }
        val b = Notification.Builder(this, CH_STATUS)
            .setSmallIcon(R.drawable.ic_stat)
            .setContentTitle(text)
            .setContentIntent(open)
            .setOngoing(true)
        // Without the helper this app cannot see what other apps copy.
        if (!e.helper.connected) {
            b.addAction(Notification.Action.Builder(null, "Send clipboard", clip).build())
        }
        val exit = PendingIntent.getService(this, 9, Intent(this, SyncService::class.java).setAction(ACT_EXIT), PendingIntent.FLAG_IMMUTABLE)
        b.addAction(Notification.Action.Builder(null, "Exit", exit).build())
        return b.build()
    }

    private fun updateNotification() {
        updateWifiLock()
        runCatching { getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, statusNotification()) }
    }

    companion object {
        const val CH_STATUS = "status"
        const val NOTIFICATION_ID = 1
        const val ACT_REJECT = "dev.androlinx.REJECT"
        const val ACT_HANGUP = "dev.androlinx.HANGUP"
        const val ACT_MIC = "dev.androlinx.MIC"
        const val ACT_EXIT = "dev.androlinx.EXIT"
        const val ACT_SMS_REPLY = "dev.androlinx.SMS_REPLY"
        const val ACT_MUTE = "dev.androlinx.MUTE"
        const val ACT_HOLD = "dev.androlinx.HOLD"
        const val ACT_ADB_CODE = "dev.androlinx.ADB_CODE"
        const val ACT_ADB_CANCEL = "dev.androlinx.ADB_CANCEL"
        const val PREF_ALWAYS = "awake_always"
        const val PREF_CONNECTED = "awake_connected"
        const val PREF_CHARGING = "awake_charging"
        /** How long after the last device disconnected the locks are kept. */
        const val GRACE_MS = 5 * 60_000L

        fun start(ctx: Context) {
            try {
                ctx.startForegroundService(Intent(ctx, SyncService::class.java))
            } catch (ex: Exception) {
                // Not allowed from the background; the next launch or boot starts it.
                Log.d(TAG, "service not started: $ex")
            }
        }

        /** Adds or removes the microphone type; must be called while the app is visible. */
        fun setMicrophone(ctx: Context, on: Boolean) {
            try {
                ctx.startService(Intent(ctx, SyncService::class.java).setAction(ACT_MIC).putExtra("on", on))
            } catch (ex: Exception) {
                Log.d(TAG, "service not reachable: $ex")
            }
        }
    }
}
