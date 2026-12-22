package dev.androlinx

import android.Manifest
import android.provider.CallLog
import android.provider.ContactsContract.CommonDataKinds.Phone
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import kotlin.concurrent.thread

/** Answers a paired device asking for this phone's contacts or recent calls. */
object PhoneData {
    private const val LOG_LIMIT = 200

    fun answer(e: Engine, conn: PeerConn, what: String, ref: Long) {
        // Off the connection's reader thread: a large address book takes a while.
        thread(name = "query-$what") {
            val reply = try {
                when {
                    !e.provider.enabled -> msg("data", "what" to what, "error" to "this phone does not share its calls")
                    what == "contacts" -> msg("data", "what" to what, "list" to contacts(e))
                    what == "call_log" -> msg("data", "what" to what, "list" to callLog(e))
                    else -> msg("data", "what" to what, "error" to "not supported by this phone")
                }
            } catch (ex: Exception) {
                Log.w(TAG, "query $what failed: $ex")
                msg("data", "what" to what, "error" to (ex.message ?: "failed on the phone"))
            }
            conn.send(reply.withRef(ref))
        }
    }

    private fun contacts(e: Engine): JSONArray {
        if (!e.hasPermission(Manifest.permission.READ_CONTACTS)) throw SecurityException("the Contacts permission is not granted on the phone")
        // One entry per contact, in the order of the address book.
        val byId = LinkedHashMap<Long, JSONObject>()
        val seen = HashSet<String>()
        val cols = arrayOf(Phone.CONTACT_ID, Phone.DISPLAY_NAME, Phone.NUMBER, Phone.TYPE, Phone.LABEL, Phone.STARRED)
        e.ctx.contentResolver.query(Phone.CONTENT_URI, cols, null, null, Phone.DISPLAY_NAME + " COLLATE LOCALIZED ASC")?.use { c ->
            while (c.moveToNext()) {
                val id = c.getLong(0)
                val number = c.getString(2)?.trim().orEmpty()
                if (number.isEmpty()) continue
                // The same number is often stored once per account.
                if (!seen.add("$id/" + number.filter { it.isDigit() || it == '+' })) continue
                val entry = byId.getOrPut(id) {
                    JSONObject().put("name", c.getString(1) ?: number).put("starred", c.getInt(5) != 0).put("numbers", JSONArray())
                }
                val type = Phone.getTypeLabel(e.ctx.resources, c.getInt(3), c.getString(4)).toString()
                entry.getJSONArray("numbers").put(JSONObject().put("n", number).put("type", type))
            }
        }
        return JSONArray(byId.values)
    }

    private fun callLog(e: Engine): JSONArray {
        if (!e.hasPermission(Manifest.permission.READ_CALL_LOG)) throw SecurityException("the Call log permission is not granted on the phone")
        val out = JSONArray()
        val uri = CallLog.Calls.CONTENT_URI.buildUpon().appendQueryParameter(CallLog.Calls.LIMIT_PARAM_KEY, LOG_LIMIT.toString()).build()
        val cols = arrayOf(CallLog.Calls.NUMBER, CallLog.Calls.CACHED_NAME, CallLog.Calls.TYPE, CallLog.Calls.DATE, CallLog.Calls.DURATION)
        e.ctx.contentResolver.query(uri, cols, null, null, CallLog.Calls.DATE + " DESC")?.use { c ->
            while (c.moveToNext()) {
                val type = when (c.getInt(2)) {
                    CallLog.Calls.INCOMING_TYPE, CallLog.Calls.ANSWERED_EXTERNALLY_TYPE -> "in"
                    CallLog.Calls.OUTGOING_TYPE -> "out"
                    CallLog.Calls.MISSED_TYPE -> "missed"
                    CallLog.Calls.REJECTED_TYPE -> "rejected"
                    CallLog.Calls.BLOCKED_TYPE -> "blocked"
                    CallLog.Calls.VOICEMAIL_TYPE -> "voicemail"
                    else -> "other"
                }
                out.put(
                    JSONObject().put("number", c.getString(0).orEmpty()).put("name", c.getString(1).orEmpty())
                        .put("type", type).put("time", c.getLong(3)).put("duration", c.getLong(4))
                )
            }
        }
        return out
    }
}
