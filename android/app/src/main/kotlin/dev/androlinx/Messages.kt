package dev.androlinx

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import org.json.JSONArray
import org.json.JSONObject

/**
 * The paired phone's text messages on this device: reading the
 * conversations, sending through the phone, and a notification with a reply
 * field when a message arrives there.
 */
class Messages(private val e: Engine) {
    private val nm = e.ctx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager

    /** Messages announced by the phone since the app started (for tests). */
    @Volatile var received = 0
        private set

    init {
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Text messages", NotificationManager.IMPORTANCE_HIGH))
    }

    /** The connected phone that shares its messages. */
    fun phone(): String? = e.peers().firstOrNull { it.connected && e.conn(it.id)?.caps?.contains("sms") == true }?.id

    fun threads(cb: (JSONArray?, String?) -> Unit) = e.client.query("sms_threads", null, phone(), cb)

    fun thread(id: String, cb: (JSONArray?, String?) -> Unit) = e.client.query("sms_thread", id, phone(), cb)

    /** Sends through the phone; `cb` gets null when the phone sent it, otherwise why not. */
    fun send(to: String, text: String, cb: (String?) -> Unit) {
        val peer = phone()
        if (peer == null) {
            cb("No paired phone is connected")
            return
        }
        e.client.ask(peer, "sms_send", msg("sms_send", "to" to to, "text" to text), 70_000) { list, error -> cb(if (list != null) null else error ?: "failed") }
    }

    fun onIncoming(conn: PeerConn, m: JSONObject) {
        if ("sms" !in conn.caps) return
        received++
        val address = m.optString("address")
        val who = m.optString("name").ifEmpty { address }
        val text = m.optString("text")
        val open = PendingIntent.getActivity(
            e.ctx, address.hashCode(),
            Intent(e.ctx, ThreadActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                .putExtra(ThreadActivity.EXTRA_ADDRESS, address).putExtra(ThreadActivity.EXTRA_NAME, who),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val reply = PendingIntent.getService(
            e.ctx, address.hashCode(),
            Intent(e.ctx, SyncService::class.java).setAction(SyncService.ACT_SMS_REPLY).putExtra("to", address),
            PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = Notification.Builder(e.ctx, CHANNEL)
            .setSmallIcon(R.drawable.ic_message)
            .setContentTitle(who)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setSubText("via ${conn.name}")
            .setCategory(Notification.CATEGORY_MESSAGE)
            .setWhen(m.optLong("time", System.currentTimeMillis()))
            .setShowWhen(true)
            .setAutoCancel(true)
            .setContentIntent(open)
            .apply {
                if (SmsData.canAnswer(address)) addAction(
                    Notification.Action.Builder(null, "Reply", reply)
                        .addRemoteInput(RemoteInput.Builder("text").setLabel("Reply").build()).build()
                )
            }
            .build()
        runCatching { nm.notify(id(address), n) }
        e.changed()
    }

    /** What to say about a message that failed with [error]: when the phone did not answer, it may have gone out. */
    fun notSent(error: String) = if (error == CallClient.LOST || error == CallClient.SILENT || error == SmsData.UNCONFIRMED) "Perhaps not sent" else "Not sent"

    /** The reply typed into the notification. */
    fun reply(to: String, text: String) {
        send(to, text) { error ->
            if (error == null) {
                nm.cancel(id(to))
            } else {
                val n = Notification.Builder(e.ctx, CHANNEL).setSmallIcon(R.drawable.ic_message)
                    .setContentTitle(notSent(error)).setContentText(error).setAutoCancel(true).build()
                runCatching { nm.notify(id(to), n) }
            }
        }
    }

    fun seen(address: String) = nm.cancel(id(address))

    private fun id(address: String) = 1000 + (address.hashCode() and 0xffff)

    companion object {
        const val CHANNEL = "messages"
    }
}
