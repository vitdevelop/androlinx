package dev.androlinx

import android.Manifest
import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.provider.Telephony
import android.telephony.SmsManager
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/**
 * The phone's text messages for paired devices: the conversations, one
 * conversation, sending, and telling the others when one arrives.
 *
 * Works beside the phone's own messaging app: reading needs the SMS
 * permission, a message sent here is stored by the system like any other.
 * Only SMS: no MMS (pictures, group messages) and no RCS chats.
 */
object SmsData {
    private const val THREADS = 100
    private const val MESSAGES = 200
    private const val SCAN = 3000
    const val PREF = "share_sms"

    /** The user wants this phone's messages on the paired devices. */
    fun wanted(e: Engine) = e.prefs.getBoolean(PREF, true)

    /** This phone serves its messages now. */
    fun enabled(e: Engine) = e.provider.enabled && wanted(e) && e.hasPermission(Manifest.permission.READ_SMS)

    fun answer(e: Engine, conn: PeerConn, what: String, arg: String, ref: Long) {
        thread(name = "query-$what") {
            val reply = try {
                when {
                    !e.provider.enabled || !wanted(e) -> msg("data", "what" to what, "error" to "this phone does not share its messages")
                    !e.hasPermission(Manifest.permission.READ_SMS) -> msg("data", "what" to what, "error" to "the SMS permission is not granted on the phone")
                    what == "sms_threads" -> msg("data", "what" to what, "list" to threads(e))
                    else -> msg("data", "what" to what, "arg" to arg, "list" to thread(e, arg))
                }
            } catch (ex: Exception) {
                Log.w(TAG, "query $what failed: $ex")
                msg("data", "what" to what, "error" to (ex.message ?: "failed on the phone"))
            }
            conn.send(reply.withRef(ref))
        }
    }

    /** Conversations, newest first: the other side, the last message, unread count. */
    private fun threads(e: Engine): JSONArray {
        val byThread = LinkedHashMap<Long, JSONObject>()
        val cols = arrayOf(Telephony.Sms.THREAD_ID, Telephony.Sms.ADDRESS, Telephony.Sms.BODY, Telephony.Sms.DATE, Telephony.Sms.TYPE, Telephony.Sms.READ)
        e.ctx.contentResolver.query(Telephony.Sms.CONTENT_URI, cols, null, null, Telephony.Sms.DATE + " DESC LIMIT $SCAN")?.use { c ->
            while (c.moveToNext()) {
                val id = c.getLong(0)
                val incoming = c.getInt(4) == Telephony.Sms.MESSAGE_TYPE_INBOX
                val t = byThread[id]
                if (t == null) {
                    if (byThread.size >= THREADS) continue
                    val address = c.getString(1).orEmpty()
                    byThread[id] = JSONObject().put("thread", id.toString()).put("address", address)
                        .put("name", e.provider.lookup(address).orEmpty())
                        .put("text", c.getString(2).orEmpty()).put("time", c.getLong(3)).put("out", !incoming)
                        .put("unread", if (incoming && c.getInt(5) == 0) 1 else 0)
                } else if (incoming && c.getInt(5) == 0) {
                    t.put("unread", t.optInt("unread") + 1)
                }
            }
        }
        return JSONArray(byThread.values)
    }

    /** One conversation, oldest first. `arg` is the thread id from [threads]. */
    private fun thread(e: Engine, arg: String): JSONArray {
        val id = arg.toLongOrNull() ?: return JSONArray()
        val rows = ArrayList<JSONObject>()
        val cols = arrayOf(Telephony.Sms.BODY, Telephony.Sms.DATE, Telephony.Sms.TYPE)
        e.ctx.contentResolver.query(
            Telephony.Sms.CONTENT_URI, cols, Telephony.Sms.THREAD_ID + "=?", arrayOf(id.toString()), Telephony.Sms.DATE + " DESC LIMIT $MESSAGES",
        )?.use { c ->
            while (c.moveToNext()) {
                val type = c.getInt(2)
                rows.add(
                    JSONObject().put("text", c.getString(0).orEmpty()).put("time", c.getLong(1))
                        .put("out", type != Telephony.Sms.MESSAGE_TYPE_INBOX)
                        .put("failed", type == Telephony.Sms.MESSAGE_TYPE_FAILED)
                )
            }
        }
        return JSONArray(rows.reversed())
    }

    /** The network did not tell in time whether a message went out. The other side knows this text. */
    const val UNCONFIRMED = "the phone did not confirm sending"

    private val next = AtomicInteger(1)

    /**
     * Whether a message can go to this address. Senders can be names; Android
     * keeps only the digits of an address, and an answer to "Info112" would go
     * to 112.
     */
    fun canAnswer(address: String): Boolean = address.none { it.isLetter() }

    /** Sends a text message from this phone and reports to the asking device how it went. */
    fun send(e: Engine, conn: PeerConn, to: String, text: String, ref: Long) {
        fun reply(error: String?) {
            conn.send((if (error == null) msg("data", "what" to "sms_send", "list" to JSONArray()) else msg("data", "what" to "sms_send", "error" to error)).withRef(ref))
        }
        val number = to.trim()
        when {
            !e.provider.enabled || !wanted(e) -> return reply("this phone does not share its messages")
            !e.hasPermission(Manifest.permission.SEND_SMS) -> return reply("the SMS permission is not granted on the phone")
            number.isEmpty() || text.isBlank() -> return reply("nothing to send")
            !canAnswer(number) -> return reply("this sender has no number to answer to")
        }
        try {
            val sms = e.ctx.getSystemService(SmsManager::class.java)
            val parts = sms.divideMessage(text)
            // The result of the last part is the result of the message.
            val action = "dev.androlinx.SMS_SENT." + next.getAndIncrement()
            var done = false
            val receiver = object : BroadcastReceiver() {
                override fun onReceive(c: Context, i: Intent) {
                    if (done) return
                    done = true
                    runCatching { e.ctx.unregisterReceiver(this) }
                    reply(
                        when (resultCode) {
                            Activity.RESULT_OK -> null
                            SmsManager.RESULT_ERROR_NO_SERVICE -> "the phone has no mobile service"
                            SmsManager.RESULT_ERROR_RADIO_OFF -> "the phone is in airplane mode"
                            else -> "the phone could not send it (error $resultCode)"
                        }
                    )
                    e.changed()
                }
            }
            e.ctx.registerReceiver(receiver, IntentFilter(action), Context.RECEIVER_NOT_EXPORTED)
            val sent = ArrayList<PendingIntent?>()
            for (i in parts.indices) {
                sent.add(
                    if (i == parts.lastIndex) {
                        PendingIntent.getBroadcast(e.ctx, 0, Intent(action).setPackage(e.ctx.packageName), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_ONE_SHOT)
                    } else null
                )
            }
            sms.sendMultipartTextMessage(number, null, parts, sent, null)
            Log.i(TAG, "sending a text message in ${parts.size} part(s)")
            e.main.postDelayed({
                if (!done) {
                    done = true
                    runCatching { e.ctx.unregisterReceiver(receiver) }
                    reply(UNCONFIRMED)
                }
            }, 60_000)
        } catch (ex: Exception) {
            Log.w(TAG, "sending a text message failed: $ex")
            reply(ex.message ?: "failed on the phone")
        }
    }

    /** A message arrived on this phone: tell the paired devices. */
    fun onReceived(e: Engine, address: String, text: String, time: Long) {
        if (!enabled(e)) return
        thread(name = "sms-in") {
            val name = e.provider.lookup(address).orEmpty()
            e.broadcast(msg("sms", "address" to address, "name" to name, "text" to text, "time" to time), "sms_client")
        }
    }
}

/** A text message arrived (the system tells every app that may receive SMS). */
class SmsReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        if (intent.action != Telephony.Sms.Intents.SMS_RECEIVED_ACTION || App.exited(ctx)) return
        val parts = Telephony.Sms.Intents.getMessagesFromIntent(intent) ?: return
        if (parts.isEmpty()) return
        val address = parts[0].displayOriginatingAddress.orEmpty()
        val text = parts.joinToString("") { it.displayMessageBody.orEmpty() }
        // By this phone's own clock, as the messaging app stores it: the time of
        // the network can be another one, and a message can be on its way for hours.
        SmsData.onReceived(App.engine, address, text, System.currentTimeMillis())
    }
}
