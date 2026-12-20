package dev.androlinx

import android.app.AppOpsManager
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.telecom.Call
import android.telecom.InCallService
import android.telecom.VideoProfile
import org.json.JSONArray
import org.json.JSONObject

/**
 * Per-call control: the system binds this service while a call exists and
 * hands over every call, which is what allows hold, resume, merge, swap and
 * real key tones, and tells calls apart when there are two.
 *
 * Android binds it only for apps allowed to "manage ongoing calls". The shell
 * helper switches that on once (see helper/Main.kt); it survives reboots.
 * Without it [CallProvider] falls back to the single-call view.
 */
class CallControl : InCallService() {
    private val ids = HashMap<Call, Int>()
    private var next = 0
    private val main = Handler(Looper.getMainLooper())
    @Volatile private var toneFree = 0L

    private val watch = object : Call.Callback() {
        override fun onStateChanged(call: Call, state: Int) = changed()
        override fun onDetailsChanged(call: Call, details: Call.Details) = changed()
        override fun onChildrenChanged(call: Call, children: MutableList<Call>) = changed()
        override fun onParentChanged(call: Call, parent: Call?) = changed()
        override fun onConferenceableCallsChanged(call: Call, conferenceableCalls: MutableList<Call>) = changed()
    }

    private fun changed() = App.engine.provider.onControlChanged()

    override fun onBind(intent: Intent?): IBinder? {
        instance = this
        return super.onBind(intent)
    }

    override fun onUnbind(intent: Intent?): Boolean {
        instance = null
        synchronized(ids) { ids.clear() }
        changed()
        return super.onUnbind(intent)
    }

    override fun onCallAdded(call: Call) {
        synchronized(ids) { ids[call] = ++next }
        call.registerCallback(watch)
        changed()
    }

    override fun onCallRemoved(call: Call) {
        call.unregisterCallback(watch)
        synchronized(ids) { ids.remove(call) }
        changed()
    }

    private fun id(call: Call) = synchronized(ids) { ids[call] }?.toString() ?: ""

    private fun state(call: Call): String? = when (call.details.state) {
        Call.STATE_RINGING, Call.STATE_SIMULATED_RINGING -> "ringing"
        Call.STATE_ACTIVE, Call.STATE_AUDIO_PROCESSING -> "active"
        Call.STATE_HOLDING -> "held"
        Call.STATE_DISCONNECTED, Call.STATE_DISCONNECTING -> null
        else -> "dialing"
    }

    /** Calls as shown to other devices: members of a conference are folded into it. */
    private fun shown(): List<Pair<Call, String>> = calls.filter { it.parent == null }.mapNotNull { c -> state(c)?.let { c to it } }

    fun list(lookup: (String) -> String?): JSONArray {
        val out = JSONArray()
        val all = shown()
        for ((c, st) in all) {
            val d = c.details
            val number = d.handle?.schemeSpecificPart.orEmpty()
            val conference = d.hasProperty(Call.Details.PROPERTY_CONFERENCE)
            val name = when {
                conference -> "Conference call" + c.children.size.let { if (it > 0) " ($it)" else "" }
                else -> (if (number.isNotEmpty()) lookup(number) else null) ?: d.callerDisplayName?.takeIf { it.isNotBlank() }
            }
            val can = JSONArray()
            if (st == "active" && d.can(Call.Details.CAPABILITY_HOLD)) can.put("hold")
            if (st == "held") can.put("unhold")
            if (st == "active" && (c.conferenceableCalls.isNotEmpty() || d.can(Call.Details.CAPABILITY_MERGE_CONFERENCE))) can.put("merge")
            out.put(
                JSONObject().put("id", id(c)).put("state", st).put("number", number).put("name", name ?: JSONObject.NULL)
                    .put("incoming", d.callDirection == Call.Details.DIRECTION_INCOMING).put("conference", conference).put("can", can)
            )
        }
        return out
    }

    val talking: Boolean get() = shown().any { it.second != "ringing" }

    /** Carries out an action; false when there is no call it applies to. */
    fun act(action: String, id: String?, key: String?): Boolean {
        val all = shown()
        val named = if (id.isNullOrEmpty()) null else all.firstOrNull { id(it.first) == id }?.first
        fun first(vararg states: String): Call? = named ?: states.firstNotNullOfOrNull { s -> all.firstOrNull { it.second == s }?.first }
        when (action) {
            "answer" -> (first("ringing") ?: return false).answer(VideoProfile.STATE_AUDIO_ONLY)
            "reject" -> (first("ringing") ?: return false).reject(false, null)
            "hangup" -> {
                val c = first("active", "dialing", "ringing", "held") ?: return false
                if (state(c) == "ringing") c.reject(false, null) else c.disconnect()
            }
            "hold" -> (first("active") ?: return false).hold()
            "unhold", "swap" -> (first("held") ?: return false).unhold()
            "merge" -> {
                val c = first("active") ?: return false
                val others = c.conferenceableCalls
                if (others.isNotEmpty()) c.conference(others[0]) else c.mergeConference()
            }
            "dtmf" -> {
                val k = key?.firstOrNull()?.takeIf { it in "0123456789*#" } ?: return false
                val c = all.firstOrNull { it.second == "active" }?.first ?: return false
                // Keys arrive in bursts; each needs its own tone and a gap to be recognised.
                val now = android.os.SystemClock.uptimeMillis()
                val at = maxOf(now, toneFree)
                toneFree = at + 280
                main.postAtTime({ runCatching { c.playDtmfTone(k) } }, at)
                main.postAtTime({ runCatching { c.stopDtmfTone() } }, at + 180)
            }
            else -> return false
        }
        return true
    }

    companion object {
        @Volatile var instance: CallControl? = null
            private set

        /** Whether the system will hand this app the calls (the app-op is allowed). */
        fun allowed(ctx: Context): Boolean = try {
            val ops = ctx.getSystemService(AppOpsManager::class.java)
            ops.unsafeCheckOpNoThrow("android:manage_ongoing_calls", android.os.Process.myUid(), ctx.packageName) == AppOpsManager.MODE_ALLOWED
        } catch (ex: Exception) {
            false
        }
    }
}
