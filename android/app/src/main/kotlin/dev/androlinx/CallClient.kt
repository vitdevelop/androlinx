package dev.androlinx

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Person
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.media.RingtoneManager
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import kotlin.concurrent.thread

class RemoteCall(
    val peer: String, val peerName: String, val id: String, val state: String, val number: String, val name: String?,
    val audioCap: String, val can: Set<String> = emptySet(), val conference: Boolean = false, val control: Boolean = false,
) {
    val who: String get() = name?.takeIf { it.isNotEmpty() } ?: number.ifEmpty { "Unknown number" }
}

/**
 * The receiving side of call sharing: shows calls happening on paired phones,
 * controls them, and carries the conversation on this device's microphone and
 * speaker. This is what makes a tablet behave like the Linux desktop.
 */
class CallClient(private val e: Engine) {
    private val nm = e.ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    private val calls = LinkedHashMap<String, List<RemoteCall>>()

    /** Phone whose call audio was requested for this device. */
    @Volatile var audioPeer: String? = null
        private set
    @Volatile var audioOn = false
        private set
    @Volatile var audioReason: String? = null
        private set
    @Volatile var muted = false
        private set
    /** Loudspeaker instead of the earpiece (only on devices that have both). */
    @Volatile var speaker = false
        private set
    val canSwitchSpeaker: Boolean get() = io?.hasEarpiece == true

    fun setMuted(on: Boolean) {
        muted = on
        notifyCalls()
        e.changed()
    }

    fun setSpeaker(on: Boolean) {
        speaker = on
        io?.speaker(on)
        e.changed()
    }

    /** The phone only sends the caller's voice; this device's microphone is not used. */
    @Volatile var listenOnly = false
        private set
    private var io: ClientAudio? = null
    /** Key tones waiting to go out in place of microphone audio. */
    private val tones = java.util.concurrent.ConcurrentLinkedQueue<ByteArray>()
    private val waiting = HashMap<String, MutableList<(JSONArray?, String?) -> Unit>>()
    private val main = android.os.Handler(android.os.Looper.getMainLooper())

    init {
        val ring = NotificationChannel(CH_RING, "Incoming calls", NotificationManager.IMPORTANCE_HIGH).apply {
            setSound(
                RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE),
                AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE).build(),
            )
            enableVibration(true)
            lockscreenVisibility = Notification.VISIBILITY_PUBLIC
        }
        val ongoing = NotificationChannel(CH_ONGOING, "Calls in progress", NotificationManager.IMPORTANCE_DEFAULT).apply {
            setSound(null, null)
        }
        nm.createNotificationChannels(listOf(ring, ongoing))
    }

    @Synchronized
    fun all(): List<RemoteCall> = calls.values.flatten()

    /** The call to show first: one that rings, else the one being talked on. */
    fun current(): RemoteCall? = all().let { all ->
        all.firstOrNull { it.state == "ringing" } ?: all.firstOrNull { it.state == "active" } ?: all.firstOrNull { it.state == "dialing" } ?: all.firstOrNull()
    }

    /** When the call being talked on started, for the timer. */
    @Volatile var since = 0L
        private set

    fun onCalls(peer: String, peerName: String, arr: JSONArray, cap: String, control: Boolean = false) {
        val list = (0 until arr.length()).mapNotNull { arr.optJSONObject(it) }.map {
            val can = it.optJSONArray("can")?.let { a -> (0 until a.length()).map { i -> a.optString(i) }.toSet() } ?: emptySet()
            RemoteCall(
                peer, peerName, it.optString("id"), it.optString("state"), it.optString("number"),
                it.optString("name").takeIf { n -> n != "null" }, cap, can, it.optBoolean("conference"), control,
            )
        }
        val wasTalking = all().any { it.state == "active" || it.state == "held" }
        synchronized(this) {
            if (list.isEmpty()) calls.remove(peer) else calls[peer] = list
        }
        val talking = all().any { it.state == "active" || it.state == "held" }
        if (talking && !wasTalking) since = android.os.SystemClock.elapsedRealtime()
        if (!talking) since = 0
        if (list.isEmpty() && audioPeer == peer) stopAudio(null)
        notifyCalls()
        e.changed()
    }

    /** Counts losses of the phone's connection while talking here; a newer one cancels an older wait. */
    private var lostTurn = 0

    fun onPeerGone(peer: String) {
        if (audioPeer == peer && audioOn) {
            // Talking here and the phone is gone for a moment (it moved between
            // Wi-Fi access points): the call, the microphone and the speaker
            // stay, and the audio flows again when the phone is back.
            val turn = synchronized(this) { ++lostTurn }
            Log.i(TAG, "phone ${peer.take(8)} lost its connection during the call; waiting for it")
            e.main.postDelayed({
                if (synchronized(this) { lostTurn } == turn && e.conn(peer) == null) {
                    Log.i(TAG, "phone ${peer.take(8)} did not come back")
                    synchronized(this) { calls.remove(peer) }
                    if (audioPeer == peer) stopAudio(null)
                    notifyCalls()
                    e.changed()
                }
            }, CallProvider.AUDIO_GRACE_MS)
            return
        }
        synchronized(this) { calls.remove(peer) }
        if (audioPeer == peer) stopAudio(null)
        notifyCalls()
    }

    /** Disconnecting from the phone on purpose: give its call audio back first. */
    fun releaseFor(peer: String) {
        if (audioPeer != peer) return
        synchronized(this) { lostTurn++ }
        e.send(peer, msg("audio", "on" to false))
        stopAudio(null)
    }

    /** The phone is connected (again): if the call was being talked on here, ask for its audio again. */
    fun onPeerReady(conn: PeerConn) {
        if (audioPeer != conn.peer) return
        synchronized(this) { lostTurn++ }
        Log.i(TAG, "phone ${conn.peer.take(8)} is back; asking for the call audio again")
        conn.send(msg("audio", "on" to true, "resume" to true))
    }

    // ---- actions ---------------------------------------------------------

    fun answer(peer: String, withAudio: Boolean = true) {
        e.send(peer, msg("call", "action" to "answer"))
        if (withAudio) requestAudio(peer)
    }

    fun reject(peer: String) = e.send(peer, msg("call", "action" to "reject"))

    fun hangup(peer: String, id: String? = null) = e.send(peer, msg("call", "action" to "hangup", "id" to id))

    /** `hold`, `unhold` or `merge` on one call of a phone that offers it. */
    fun act(call: RemoteCall, action: String) = e.send(call.peer, msg("call", "action" to action, "id" to call.id))

    /** The first connected phone that shares its calls. */
    fun phone(): String? = e.peers().firstOrNull { it.connected && e.conn(it.id)?.caps?.contains("telephony") == true }?.id

    /** Whether keys can be sent as tones into the call. */
    val canSendTones get() = current()?.let { it.control && it.state == "active" } == true || (audioOn && !listenOnly)

    /**
     * Sends a key as a tone into the call (menus like "press 1"). A phone
     * with call control plays a real key tone; otherwise the tone is mixed
     * into the voice sent from this device.
     */
    fun dtmf(key: Char) {
        val call = current()
        if (call != null && call.control && call.state == "active") {
            e.send(call.peer, msg("call", "action" to "dtmf", "key" to key.toString()))
        } else if (audioOn && !listenOnly) {
            Dtmf.chunks(key)?.let { tones.addAll(it) }
        }
    }

    /**
     * Asks the phone for its `contacts` or `call_log`. The answer (a list or
     * an error text) is delivered on the main thread.
     */
    fun query(what: String, arg: String? = null, from: String? = phone(), cb: (JSONArray?, String?) -> Unit) {
        val peer = from
        if (peer == null) {
            cb(null, "No paired phone is connected")
            return
        }
        synchronized(waiting) { waiting.getOrPut(what) { mutableListOf() }.add(cb) }
        e.send(peer, if (arg == null) msg("query", "what" to what) else msg("query", "what" to what, "arg" to arg))
        // A phone running an older version never answers.
        main.postDelayed({ onData(what, null, "The phone did not answer") }, 10_000)
    }

    /** Waits for an answer named `what` that was asked for by other means than [query]. */
    fun expect(what: String, cb: (JSONArray?, String?) -> Unit) {
        synchronized(waiting) { waiting.getOrPut(what) { mutableListOf() }.add(cb) }
        main.postDelayed({ onData(what, null, "The phone did not answer") }, 70_000)
    }

    fun onData(what: String, list: JSONArray?, error: String?) {
        val cbs = synchronized(waiting) { waiting.remove(what) } ?: return
        main.post { cbs.forEach { it(list, if (list == null) error ?: "failed" else null) } }
    }

    /** Dials through the first connected phone that shares its calls. */
    fun dial(number: String, withAudio: Boolean = true): Boolean {
        val peer = phone() ?: return false
        e.send(peer, msg("call", "action" to "dial", "number" to number))
        if (withAudio) requestAudio(peer)
        return true
    }

    fun requestAudio(peer: String) {
        if (!e.hasPermission(Manifest.permission.RECORD_AUDIO)) {
            audioReason = "microphone permission is missing on this device"
            e.changed()
            return
        }
        audioPeer?.takeIf { it != peer }?.let { e.send(it, msg("audio", "on" to false)) }
        audioPeer = peer
        audioReason = null
        muted = false
        e.send(peer, msg("audio", "on" to true))
        e.changed()
    }

    fun releaseAudio() {
        val peer = audioPeer ?: return
        e.send(peer, msg("audio", "on" to false))
        stopAudio(null)
    }

    fun onAudioState(peer: String, on: Boolean, reason: String?, listen: Boolean) {
        if (peer != audioPeer) {
            // The phone carries the call audio here, but this device does not
            // want it (any more): hand it back, or nobody hears the call.
            if (on) e.send(peer, msg("audio", "on" to false))
            return
        }
        if (on) {
            listenOnly = listen
            synchronized(this) {
                if (io == null) {
                    try {
                        // The microphone needs the service to be a "microphone" foreground service.
                        SyncService.setMicrophone(e.ctx, true)
                        tones.clear()
                        io = ClientAudio(e.ctx) { pcm ->
                            val tone = if (listenOnly) null else tones.poll()
                            if (tone != null) e.conn(peer)?.sendAudio(tone) else if (!muted && !listenOnly) e.conn(peer)?.sendAudio(pcm)
                        }
                        audioOn = true
                        speaker = false
                    } catch (ex: Exception) {
                        Log.w(TAG, "cannot start call audio: $ex")
                        audioReason = "cannot open the microphone here"
                        e.send(peer, msg("audio", "on" to false))
                        audioPeer = null
                    }
                }
            }
        } else {
            stopAudio(reason ?: "stopped")
        }
        notifyCalls()
        e.changed()
    }

    private fun stopAudio(reason: String?) {
        synchronized(this) {
            io?.stop()
            io = null
            audioOn = false
            audioPeer = null
            audioReason = reason
        }
        SyncService.setMicrophone(e.ctx, false)
        e.changed()
    }

    fun play(pcm: ByteArray) {
        io?.play(pcm)
    }

    // ---- notifications ---------------------------------------------------

    private fun service(action: String, peer: String): PendingIntent {
        val i = Intent(e.ctx, SyncService::class.java).setAction(action).putExtra("peer", peer)
        return PendingIntent.getService(e.ctx, action.hashCode(), i, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun activity(action: String?): PendingIntent {
        val i = Intent(e.ctx, CallActivity::class.java).setAction(action).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return PendingIntent.getActivity(e.ctx, action.hashCode(), i, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    /** Whether the notification shown now is a ringing one. */
    private var ringingShown = false

    @Synchronized
    private fun notifyCalls() {
        val call = current()
        if (call == null) {
            ringingShown = false
            nm.cancel(NOTIFICATION_ID)
            return
        }
        val person = Person.Builder().setName(call.who).setImportant(true).build()
        val ringing = call.state == "ringing"
        // The call was answered (here or on another device) or the ringing one
        // is gone: the ringtone repeats until its notification is removed, and
        // replacing it with the ongoing one does not stop it.
        if (ringingShown && !ringing) nm.cancel(NOTIFICATION_ID)
        ringingShown = ringing
        val b = Notification.Builder(e.ctx, if (ringing) CH_RING else CH_ONGOING)
            .setSmallIcon(R.drawable.ic_stat)
            .setContentText("via ${call.peerName}")
            .setCategory(Notification.CATEGORY_CALL)
            .setOngoing(true)
            .setContentIntent(activity(null))
            // Required for the call style outside a phone-call foreground service.
            .setFullScreenIntent(activity(null), ringing)
        if (ringing) {
            // Answering opens the activity: the microphone may only be opened from the foreground.
            b.style = Notification.CallStyle.forIncomingCall(person, service(SyncService.ACT_REJECT, call.peer), activity(CallActivity.ACT_ANSWER))
        } else {
            b.style = Notification.CallStyle.forOngoingCall(person, service(SyncService.ACT_HANGUP, call.peer))
            b.setOnlyAlertOnce(true)
            if (since != 0L && call.state != "dialing") {
                b.setUsesChronometer(true)
                b.setWhen(System.currentTimeMillis() - (android.os.SystemClock.elapsedRealtime() - since))
            }
            b.setContentText(
                when {
                    call.state == "dialing" -> "Calling via ${call.peerName}…"
                    call.state == "held" -> "On hold · via ${call.peerName}"
                    audioPeer == call.peer && audioOn && muted -> "Muted · via ${call.peerName}"
                    else -> "via ${call.peerName}"
                }
            )
            // Besides hanging up: the two things wanted without opening the app.
            if (audioPeer == call.peer && audioOn && !listenOnly) {
                b.addAction(Notification.Action.Builder(null, if (muted) "Unmute" else "Mute", service(SyncService.ACT_MUTE, call.peer)).build())
            }
            if ("hold" in call.can) b.addAction(Notification.Action.Builder(null, "Hold", service(SyncService.ACT_HOLD, call.peer)).build())
            if ("unhold" in call.can) b.addAction(Notification.Action.Builder(null, "Resume", service(SyncService.ACT_HOLD, call.peer)).build())
        }
        val n = b.build()
        if (ringing) n.flags = n.flags or Notification.FLAG_INSISTENT
        runCatching { nm.notify(NOTIFICATION_ID, n) }.onFailure { Log.w(TAG, "call notification: $it") }
    }

    @Synchronized
    fun statusJson(): JSONObject {
        val arr = JSONArray()
        for (c in calls.values.flatten()) {
            arr.put(JSONObject().put("peer", c.peer).put("state", c.state).put("number", c.number).put("name", c.name ?: JSONObject.NULL).put("audio_cap", c.audioCap))
        }
        return JSONObject().put("calls", arr).put("audio_peer", audioPeer ?: JSONObject.NULL).put("audio_on", audioOn)
            .put("audio_reason", audioReason ?: JSONObject.NULL).put("muted", muted).put("listen_only", listenOnly)
    }

    companion object {
        const val CH_RING = "calls_incoming"
        const val CH_ONGOING = "calls_ongoing"
        const val NOTIFICATION_ID = 2
    }
}

/** Microphone capture and speaker playback for a relayed call (16 kHz mono PCM). */
class ClientAudio(ctx: Context, private val onMic: (ByteArray) -> Unit) {
    private val am = ctx.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private val record: AudioRecord
    private val track: AudioTrack
    @Volatile private var running = true

    init {
        am.mode = AudioManager.MODE_IN_COMMUNICATION
        val inMin = AudioRecord.getMinBufferSize(Proto.AUDIO_RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        @Suppress("MissingPermission")
        record = AudioRecord(
            MediaRecorder.AudioSource.VOICE_COMMUNICATION, Proto.AUDIO_RATE, AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT, maxOf(inMin, Proto.AUDIO_CHUNK * 4),
        )
        val outMin = AudioTrack.getMinBufferSize(Proto.AUDIO_RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT)
        track = AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
            )
            .setAudioFormat(
                AudioFormat.Builder().setSampleRate(Proto.AUDIO_RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build()
            )
            .setBufferSizeInBytes(maxOf(outMin, Proto.AUDIO_CHUNK * 4))
            .setTransferMode(AudioTrack.MODE_STREAM)
            .build()
        if (record.state != AudioRecord.STATE_INITIALIZED) {
            record.release()
            track.release()
            am.mode = AudioManager.MODE_NORMAL
            throw IllegalStateException("microphone unavailable")
        }
        track.play()
        record.startRecording()
        thread(name = "call-mic", isDaemon = true) {
            val buf = ByteArray(Proto.AUDIO_CHUNK)
            while (running) {
                var got = 0
                while (running && got < buf.size) {
                    val n = record.read(buf, got, buf.size - got)
                    if (n <= 0) break
                    got += n
                }
                if (got < buf.size) break
                onMic(buf.copyOf())
            }
        }
    }

    fun play(pcm: ByteArray) {
        if (running) track.write(pcm, 0, pcm.size, AudioTrack.WRITE_NON_BLOCKING)
    }

    val hasEarpiece: Boolean = runCatching {
        am.availableCommunicationDevices.any { it.type == android.media.AudioDeviceInfo.TYPE_BUILTIN_EARPIECE }
    }.getOrDefault(false)

    fun speaker(on: Boolean) {
        runCatching {
            val dev = am.availableCommunicationDevices.firstOrNull { it.type == android.media.AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }
            if (on && dev != null) am.setCommunicationDevice(dev) else am.clearCommunicationDevice()
        }
    }

    fun stop() {
        if (!running) return
        running = false
        runCatching { record.stop() }
        runCatching { record.release() }
        runCatching { track.stop() }
        runCatching { track.release() }
        runCatching { am.clearCommunicationDevice() }
        am.mode = AudioManager.MODE_NORMAL
    }
}

/** In-band key tones, the same as the Linux daemon makes: 160 ms of tone, 80 ms of silence. */
object Dtmf {
    private val rows = doubleArrayOf(697.0, 770.0, 852.0, 941.0)
    private val cols = doubleArrayOf(1209.0, 1336.0, 1477.0)

    fun chunks(key: Char): List<ByteArray>? {
        val i = "123456789*0#".indexOf(key)
        if (i < 0) return null
        val samples = Proto.AUDIO_CHUNK / 2
        val toneLen = 8 * samples
        val pcm = ByteArray(12 * Proto.AUDIO_CHUNK)
        for (n in 0 until toneLen) {
            val t = n.toDouble() / Proto.AUDIO_RATE
            val edge = minOf(minOf(n, toneLen - 1 - n) / 80.0, 1.0)
            val v = (edge * 0.3 * (Math.sin(2 * Math.PI * rows[i / 3] * t) + Math.sin(2 * Math.PI * cols[i % 3] * t)) * 32767).toInt()
            pcm[2 * n] = v.toByte()
            pcm[2 * n + 1] = (v shr 8).toByte()
        }
        return (0 until 12).map { pcm.copyOfRange(it * Proto.AUDIO_CHUNK, (it + 1) * Proto.AUDIO_CHUNK) }
    }
}
