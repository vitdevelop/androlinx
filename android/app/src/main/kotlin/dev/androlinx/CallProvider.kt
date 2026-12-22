package dev.androlinx

import android.Manifest
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.ContactsContract
import android.telecom.TelecomManager
import android.telephony.TelephonyCallback
import android.telephony.TelephonyManager
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject

/**
 * Shares this phone's cellular calls with paired devices: reports call state,
 * executes answer / reject / hang up / dial, and relays call audio through the
 * shell helper when a device asks to talk.
 */
class CallProvider(private val e: Engine) {
    private val tm = e.ctx.getSystemService(Context.TELEPHONY_SERVICE) as TelephonyManager
    private val telecom = e.ctx.getSystemService(Context.TELECOM_SERVICE) as TelecomManager

    /** A SIM (or eSIM) is in this device: only then are there calls to share. */
    var hasSim: Boolean = detectSim()
        private set

    /** The user's choice; only matters with a SIM. */
    val wanted: Boolean get() = e.prefs.getBoolean("provider", true)

    /** With a SIM this device shares its calls and is a client of other phones; without one it is only a client. */
    var enabled: Boolean = hasSim && wanted
        private set

    /** For tests over adb: pretend the SIM is there or not. */
    var simOverride: Boolean? = null

    private fun detectSim(): Boolean {
        simOverride?.let { return it }
        if (!e.ctx.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY)) return false
        return try {
            (0 until maxOf(tm.activeModemCount, 1)).any {
                tm.getSimState(it) !in setOf(TelephonyManager.SIM_STATE_ABSENT, TelephonyManager.SIM_STATE_UNKNOWN, TelephonyManager.SIM_STATE_NOT_READY)
            }
        } catch (ex: Exception) {
            false
        }
    }

    /** Looks at the SIM again (it can be inserted, removed or still loading at boot). */
    fun refreshRole() {
        val sim = detectSim()
        val on = sim && wanted
        if (sim == hasSim && on == enabled) return
        hasSim = sim
        enabled = on
        Log.i(TAG, "role: " + if (on) "phone and client" else "client only")
        start()
        e.capsChanged()
        broadcastCalls()
        e.changed()
    }

    private var state = TelephonyManager.CALL_STATE_IDLE
    private var number = ""
    private var contact: String? = null
    private var incoming = false
    private var seq = 0
    /** Number we were asked to dial, until the call shows up. */
    private var pendingDial: String? = null
    private var registered = false

    /** Device that asked for the call audio, if any. */
    @Volatile var audioPeer: String? = null
        private set
    @Volatile var audioOn = false
        private set
    private var audioMode = "full"

    fun setEnabled(on: Boolean) {
        e.prefs.edit().putBoolean("provider", on).apply()
        refreshRole()
    }

    private var simWatch = false

    private fun watchSim() {
        if (simWatch) return
        simWatch = true
        val rx = object : BroadcastReceiver() {
            override fun onReceive(c: Context?, i: Intent?) = refreshRole()
        }
        runCatching { e.ctx.registerReceiver(rx, IntentFilter("android.intent.action.SIM_STATE_CHANGED"), Context.RECEIVER_EXPORTED) }
    }

    /** Registers for call state; safe to call again after permissions change. */
    @Synchronized
    fun start() {
        watchSim()
        if (registered || !enabled || !e.hasPermission(Manifest.permission.READ_PHONE_STATE)) return
        try {
            tm.registerTelephonyCallback(e.ctx.mainExecutor, object : TelephonyCallback(), TelephonyCallback.CallStateListener {
                override fun onCallStateChanged(s: Int) = onState(s, null)
            })
            // The broadcast is the only source of the phone number (needs READ_CALL_LOG).
            val rx = object : BroadcastReceiver() {
                override fun onReceive(c: Context?, i: Intent) {
                    val s = when (i.getStringExtra(TelephonyManager.EXTRA_STATE)) {
                        TelephonyManager.EXTRA_STATE_RINGING -> TelephonyManager.CALL_STATE_RINGING
                        TelephonyManager.EXTRA_STATE_OFFHOOK -> TelephonyManager.CALL_STATE_OFFHOOK
                        else -> TelephonyManager.CALL_STATE_IDLE
                    }
                    @Suppress("DEPRECATION")
                    onState(s, i.getStringExtra(TelephonyManager.EXTRA_INCOMING_NUMBER))
                }
            }
            e.ctx.registerReceiver(rx, IntentFilter(TelephonyManager.ACTION_PHONE_STATE_CHANGED), Context.RECEIVER_EXPORTED)
            registered = true
            onState(tm.callStateForSubscription, null)
        } catch (ex: Exception) {
            Log.w(TAG, "cannot watch call state: $ex")
        }
    }

    private fun onState(s: Int, num: String?) {
        var stopAudio = false
        synchronized(this) {
            val before = Triple(state, number, contact)
            when (s) {
                TelephonyManager.CALL_STATE_RINGING -> if (state != s) {
                    seq++
                    incoming = true
                    number = ""
                    contact = null
                }
                TelephonyManager.CALL_STATE_OFFHOOK -> if (state == TelephonyManager.CALL_STATE_IDLE) {
                    seq++
                    incoming = false
                    number = pendingDial ?: ""
                    contact = null
                }
                else -> {
                    number = ""
                    contact = null
                    // The end of a call can be told twice, the second time when
                    // the next number is being dialed already.
                    if (state != s) pendingDial = null
                    stopAudio = audioPeer != null
                }
            }
            state = s
            if (!num.isNullOrEmpty() && s != TelephonyManager.CALL_STATE_IDLE && number.isEmpty()) number = num
            if (number.isNotEmpty() && contact == null) contact = lookup(number)
            if (before == Triple(state, number, contact)) return
        }
        Log.i(TAG, "call state $s")
        if (stopAudio) endAudio(null)
        broadcastCalls()
        if (s == TelephonyManager.CALL_STATE_OFFHOOK) tryStartAudio()
        e.changed()
    }

    fun lookup(num: String): String? {
        if (num.isEmpty()) return null
        if (!e.hasPermission(Manifest.permission.READ_CONTACTS)) return null
        return try {
            val uri = Uri.withAppendedPath(ContactsContract.PhoneLookup.CONTENT_FILTER_URI, Uri.encode(num))
            e.ctx.contentResolver.query(uri, arrayOf(ContactsContract.PhoneLookup.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            }
        } catch (ex: Exception) {
            null
        }
    }

    /** Hold, merge and the like are available (see [CallControl]). */
    val control: Boolean get() = enabled && CallControl.allowed(e.ctx)

    /** Which calls exist and which of them is being talked on, to notice a change. */
    private var callsShape = ""

    fun onControlChanged() {
        broadcastCalls()
        keepAudioAway()
        e.changed()
    }

    /**
     * While another device carries the call: when a call is added, answered,
     * swapped or ended, the phone takes the audio back for itself, so the
     * helper is told to take it away again.
     */
    private fun keepAudioAway() {
        val list = runCatching { CallControl.instance?.list(::lookup) }.getOrNull()
        val shape = if (list == null) "" else (0 until list.length()).joinToString(",") {
            val c = list.optJSONObject(it)
            c?.optString("id") + ":" + c?.optString("state")
        }
        val changed = synchronized(this) {
            val was = callsShape
            callsShape = shape
            was != shape && audioOn && audioPeer != null && shape.isNotEmpty()
        }
        if (changed) {
            Log.i(TAG, "calls changed while another device carries the audio")
            e.helper.command("audio_redirect")
        }
    }

    @Synchronized
    private fun callsMsg(): JSONObject {
        val ctl = CallControl.instance
        if (enabled && ctl != null) {
            val list = runCatching { ctl.list(::lookup) }.getOrNull()
            if (list != null && list.length() > 0) return msg("calls", "calls" to list, "audio" to e.helper.audioCap, "control" to true)
        }
        val calls = JSONArray()
        if (enabled && state != TelephonyManager.CALL_STATE_IDLE) {
            calls.put(
                JSONObject().put("id", seq.toString())
                    .put("state", if (state == TelephonyManager.CALL_STATE_RINGING) "ringing" else "active")
                    .put("number", number).put("name", contact ?: JSONObject.NULL).put("incoming", incoming)
            )
        }
        return msg("calls", "calls" to calls, "audio" to e.helper.audioCap, "control" to control)
    }

    fun broadcastCalls() {
        if (enabled || state == TelephonyManager.CALL_STATE_IDLE) e.broadcast(callsMsg(), "telephony_client")
    }

    fun sendCallsTo(conn: PeerConn) {
        if (enabled && "telephony_client" in conn.caps) conn.send(callsMsg())
    }

    fun onHelperChanged() {
        if (!e.helper.connected && audioPeer != null) endAudio("the helper on the phone stopped")
        broadcastCalls()
    }

    // ---- actions requested by other devices ------------------------------

    fun onAction(action: String, num: String, id: String? = null, key: String? = null) {
        if (!enabled) return
        Log.i(TAG, "remote call action: $action")
        try {
            if (action != "dial" && CallControl.instance?.let { c -> runCatching { c.act(action, id, key) }.getOrDefault(false) } == true) return
            when (action) {
                "answer" -> telecom.acceptRingingCall()
                "reject", "hangup" -> @Suppress("DEPRECATION") telecom.endCall()
                "dial" -> {
                    // "Info112", the name some messages come from, is no number:
                    // without its letters it would be a call to 112.
                    synchronized(this) { pendingDial = null }
                    if (num.any { it.isLetter() }) return
                    // An extension ("5550101,12") is not part of the number to call.
                    val clean = num.substringBefore(',').substringBefore(';').filter { it.isDigit() || it in "+*#" }
                    if (clean.isEmpty()) return
                    synchronized(this) { pendingDial = clean }
                    dropWithoutCall()
                    telecom.placeCall(Uri.fromParts("tel", clean, null), null)
                }
            }
        } catch (ex: SecurityException) {
            Log.w(TAG, "call action $action needs a permission: $ex")
            synchronized(this) { pendingDial = null }
        }
    }

    /** Counts dialed numbers; a newer one cancels an older wait. */
    private var dialTurn = 0

    /**
     * A number that was dialed, and a wish for the sound of that call, are
     * forgotten when no call comes of it: they must not end up with the next
     * call. Not at once, since Android may ask first which SIM to use.
     */
    private fun dropWithoutCall() {
        val turn = synchronized(this) { ++dialTurn }
        e.main.postDelayed({
            val over = synchronized(this) {
                (dialTurn == turn && pendingDial != null && state == TelephonyManager.CALL_STATE_IDLE).also { if (it) pendingDial = null }
            }
            if (over) audioPeer?.let { noCallFor(it) }
        }, DIAL_WAIT_MS)
    }

    /** Tells a device that wants the sound of a call that there is none. */
    private fun noCallFor(peer: String) {
        if (audioPeer == peer) endAudio(NO_CALL) else e.send(peer, msg("audio_state", "on" to false, "reason" to NO_CALL))
        e.conn(peer)?.let { sendCallsTo(it) }
        e.changed()
    }

    // ---- call audio ------------------------------------------------------

    /** [resume]: asked again after a lost connection, for the call the device was carrying. */
    fun onAudioRequest(peer: String, on: Boolean, resume: Boolean = false) {
        if (!enabled) return
        if (on && resume) {
            // Only for audio this phone kept for that very device while it was
            // away. Once the wait is over the call is back at the handset (or
            // over, or it is another call by now), and it must not be pulled
            // away from whoever is talking there.
            val current = audioPeer
            val why = when {
                current == peer -> null
                current != null -> "moved to another device"
                else -> "the call audio went back to the phone"
            }
            if (why != null) {
                e.send(peer, msg("audio_state", "on" to false, "reason" to why))
                return
            }
        }
        if (!on) {
            if (audioPeer == peer) {
                e.helper.command("audio_stop")
                synchronized(this) {
                    audioPeer = null
                    audioOn = false
                }
                e.changed()
            }
            return
        }
        if (synchronized(this) { state == TelephonyManager.CALL_STATE_IDLE && pendingDial == null }) {
            // The number could not be dialed, or the call is over by now. The
            // sound of the next call is not meant.
            return noCallFor(peer)
        }
        val previous = synchronized(this) {
            val p = audioPeer
            audioPeer = peer
            p
        }
        if (previous != null && previous != peer) e.send(previous, msg("audio_state", "on" to false, "reason" to "moved to another device"))
        if (audioOn) {
            // The helper is already streaming; only the destination changed.
            e.send(peer, msg("audio_state", "on" to true, "mode" to audioMode))
        } else {
            tryStartAudio()
        }
        e.changed()
    }

    private fun tryStartAudio() {
        val peer = audioPeer ?: return
        if (synchronized(this) { state } != TelephonyManager.CALL_STATE_OFFHOOK) return
        if (!e.helper.connected || e.helper.audioCap == "none") {
            val why = if (e.helper.connected) "this phone does not expose call audio" else "the helper is not running on the phone"
            e.send(peer, msg("audio_state", "on" to false, "reason" to why))
            audioPeer = null
            return
        }
        e.helper.command("audio_start")
    }

    fun onHelperAudio(on: Boolean, error: String?, mode: String) {
        val peer = audioPeer ?: run {
            if (on) e.helper.command("audio_stop")
            return
        }
        if (on) {
            synchronized(this) {
                audioOn = true
                audioMode = mode
            }
            e.send(peer, msg("audio_state", "on" to true, "mode" to mode))
        } else {
            endAudio(error ?: "stopped")
        }
        e.changed()
    }

    /** Stops relaying. With a `reason` the listening device is told why. */
    private fun endAudio(reason: String?) {
        val peer = synchronized(this) {
            val p = audioPeer
            audioPeer = null
            audioOn = false
            p
        } ?: return
        e.helper.command("audio_stop")
        if (reason != null) e.send(peer, msg("audio_state", "on" to false, "reason" to reason))
    }

    fun onDownlink(pcm: ByteArray) {
        val peer = audioPeer ?: return
        e.conn(peer)?.sendAudio(pcm)
    }

    /** Counts losses of the audio device's connection; a newer one cancels an older wait. */
    private var lostTurn = 0

    /**
     * The device carrying the call audio lost its connection. That happens
     * when this phone moves between Wi-Fi access points (a repeater and the
     * router), and the device is back a few seconds later: the call audio stays
     * away from the phone for [AUDIO_GRACE_MS], and only then returns to it.
     */
    fun onPeerGone(peer: String) {
        if (audioPeer != peer) return
        if (!audioOn || synchronized(this) { state } != TelephonyManager.CALL_STATE_OFFHOOK) {
            endAudio(null)
            return
        }
        val turn = synchronized(this) { ++lostTurn }
        Log.i(TAG, "audio device ${peer.take(8)} lost its connection; keeping the call audio for it")
        e.main.postDelayed({
            if (synchronized(this) { lostTurn } == turn && audioPeer == peer && e.conn(peer) == null) {
                Log.i(TAG, "audio device ${peer.take(8)} did not come back; call audio back to the phone")
                endAudio(null)
            }
        }, AUDIO_GRACE_MS)
    }

    /**
     * The device is being disconnected on purpose (unpaired, or this app
     * exits): the call audio comes back to the phone now, and the device is
     * told so, instead of waiting for it to return.
     */
    fun releaseFor(peer: String, why: String) {
        if (audioPeer != peer) return
        synchronized(this) { lostTurn++ }
        endAudio(why)
    }

    /** A device is connected (again): if it carries the call audio, it continues there. */
    fun onPeerReady(conn: PeerConn) {
        if (audioPeer != conn.peer || !audioOn) return
        synchronized(this) { lostTurn++ }
        Log.i(TAG, "audio device ${conn.peer.take(8)} is back; call audio continues there")
        conn.send(msg("audio_state", "on" to true, "mode" to audioMode))
    }

    @Synchronized
    fun statusJson(): JSONObject = JSONObject().put("enabled", enabled).put("sim", hasSim).put("control", control).put("registered", registered)
        .put("state", state).put("number", number).put("audio_peer", audioPeer ?: JSONObject.NULL).put("audio_on", audioOn)

    companion object {
        /** How long the call audio waits for a device that lost its connection. */
        const val AUDIO_GRACE_MS = 20_000L

        /** How long a dialed number waits for its call: Android may ask which SIM to use. */
        private const val DIAL_WAIT_MS = 60_000L
        private const val NO_CALL = "no call was started"
    }
}
