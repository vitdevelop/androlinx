package dev.androlinx

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.util.Log

/**
 * Clipboard sync. Writing the clipboard is always allowed. Reading it is only
 * allowed while this app has focus, so changes made in other apps arrive
 * through the shell helper ([HelperLink]) when it is running, or through
 * [ClipActivity] ("Send clipboard" in the notification, or the share sheet).
 */
class ClipSync(private val e: Engine) {
    private val cm = e.ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    @Volatile private var lastHash: String? = null
    /** The last text copied on this device, and when. */
    @Volatile private var lastLocal: Entry? = null

    /** A copied text: [from] is the device it came from, empty for this one. */
    class Entry(val text: String, val from: String, val time: Long)

    /**
     * What was copied here and on the paired devices, newest first. Kept in
     * memory only: it is gone when the app stops.
     */
    private val history = ArrayDeque<Entry>()

    fun entries(): List<Entry> = synchronized(history) { history.toList() }

    fun clearHistory() {
        synchronized(history) { history.clear() }
        e.changed()
    }

    private fun remember(text: String, from: String) {
        synchronized(history) {
            history.removeAll { it.text == text }
            history.addFirst(Entry(text, from, System.currentTimeMillis()))
            while (history.size > HISTORY) history.removeLast()
        }
        e.changed()
    }

    /** Copies an earlier entry again, here and on the paired devices. */
    fun use(entry: Entry) {
        lastHash = null
        e.main.post { runCatching { cm.setPrimaryClip(ClipData.newPlainText("AndroLinx", entry.text)) } }
        onLocal(entry.text)
    }

    fun start() {
        e.main.post { cm.addPrimaryClipChangedListener { readLocal() } }
    }

    /** Reads the system clipboard if this app may; returns whether text was read. */
    fun readLocal(): Boolean {
        return try {
            val clip = cm.primaryClip ?: return false
            if (clip.description?.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true) return false
            if (clip.itemCount == 0) return false
            val text = clip.getItemAt(0).coerceToText(e.ctx)?.toString() ?: return false
            onLocal(text)
            true
        } catch (ex: Exception) {
            false
        }
    }

    /** Text copied on this device. */
    fun onLocal(text: String) {
        if (text.isEmpty() || text.toByteArray().size > Proto.MAX_CLIP) return
        val h = Proto.hex(Proto.sha256(text.toByteArray()))
        if (h == lastHash) return
        lastHash = h
        Log.d(TAG, "local clipboard: ${text.length} chars")
        lastLocal = Entry(text, "", System.currentTimeMillis())
        remember(text, "")
        e.broadcast(msg("clip", "mime" to "text/plain", "text" to text), "clipboard")
    }

    /**
     * A device has just connected. Text copied here while it was away would
     * otherwise never reach it, so the latest one is sent now: only when it
     * is recent, and still the newest text this device knows.
     */
    fun onPeerReady(conn: PeerConn) {
        val l = lastLocal ?: return
        if ("clipboard" !in conn.caps) return
        if (System.currentTimeMillis() - l.time > CATCH_UP_MS) return
        if (Proto.hex(Proto.sha256(l.text.toByteArray())) != lastHash) return
        Log.d(TAG, "clipboard: sending what was copied while ${conn.peer.take(8)} was away")
        conn.send(msg("clip", "mime" to "text/plain", "text" to l.text))
    }

    /** Text copied on another device. */
    fun onRemote(text: String, from: String) {
        if (text.isEmpty() || text.toByteArray().size > Proto.MAX_CLIP) return
        val h = Proto.hex(Proto.sha256(text.toByteArray()))
        if (h == lastHash) return
        lastHash = h
        Log.d(TAG, "remote clipboard: ${text.length} chars")
        remember(text, from)
        e.main.post {
            runCatching { cm.setPrimaryClip(ClipData.newPlainText("AndroLinx", text)) }
        }
    }

    companion object {
        /** How old a copied text may be to still be sent to a device that connects. */
        const val CATCH_UP_MS = 10 * 60_000L
        /** How many copied texts are remembered. */
        const val HISTORY = 50
    }
}
