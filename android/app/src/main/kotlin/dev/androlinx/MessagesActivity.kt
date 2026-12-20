package dev.androlinx

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.graphics.Typeface
import android.os.Bundle
import android.text.InputType
import android.text.TextUtils
import android.text.format.DateUtils
import android.view.Gravity
import android.widget.EditText
import android.widget.LinearLayout
import org.json.JSONArray

/** The paired phone's text message conversations. */
class MessagesActivity : Activity() {
    private val e get() = App.engine
    private lateinit var content: LinearLayout
    private var list: JSONArray? = null
    private var note: String? = "Loading…"
    private var seen = -1
    private val onChange: () -> Unit = {
        // A message arrived on the phone: read the list again.
        if (e.messages.received != seen) load()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        App.resume(this)
        val root = column(16)
        root.addView(toolbar("Messages", { finish() }, button("New", Btn.TEXT) { compose() }))
        content = column()
        root.addView(content)
        setScreen(root, scroll = true) { load() }
    }

    override fun onStart() {
        super.onStart()
        e.addListener(onChange)
        load()
    }

    override fun onStop() {
        e.removeListener(onChange)
        super.onStop()
    }

    private fun load() {
        seen = e.messages.received
        e.messages.threads { l, error ->
            if (l != null) {
                list = l
                note = if (l.length() == 0) "No text messages on the phone." else null
            } else if (list == null) {
                note = error
            }
            show()
        }
    }

    private fun show() {
        content.removeAllViews()
        note?.let { content.addView(card(text(it, 15f, dim = true))) }
        val l = list ?: return
        if (l.length() == 0) return
        val box = card()
        for (i in 0 until l.length()) {
            val t = l.getJSONObject(i)
            val address = t.optString("address")
            val who = t.optString("name").ifEmpty { address }
            val unread = t.optInt("unread") > 0
            val time = DateUtils.getRelativeTimeSpanString(t.optLong("time"), System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_ALL)
            val texts = column().apply {
                addView(
                    row(
                        text(who, 16f, bold = unread).apply { maxLines = 1; ellipsize = TextUtils.TruncateAt.END }.weight(),
                        text(time, 12f, dim = !unread).startMargin(8),
                    )
                )
                addView(
                    text((if (t.optBoolean("out")) "You: " else "") + t.optString("text").replace('\n', ' '), 13f, dim = !unread).apply {
                        maxLines = 2
                        ellipsize = TextUtils.TruncateAt.END
                        if (unread) typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
                    }
                )
            }
            val line = row(avatar(t.optString("name").ifEmpty { "" }, 40), texts.weight().startMargin(12)).apply {
                setPadding(dp(4), dp(10), dp(4), dp(10))
                gravity = Gravity.CENTER_VERTICAL
                isClickable = true
                background = pressedState(null, android.graphics.drawable.GradientDrawable().apply { setColor(PRESSED); cornerRadius = dp(12).toFloat() })
                setOnClickListener { open(address, who, t.optString("thread")) }
            }
            box.addView(line)
        }
        content.addView(box)
    }

    private fun open(address: String, name: String, thread: String?) {
        startActivity(
            Intent(this, ThreadActivity::class.java).putExtra(ThreadActivity.EXTRA_ADDRESS, address)
                .putExtra(ThreadActivity.EXTRA_NAME, name).putExtra(ThreadActivity.EXTRA_THREAD, thread)
        )
    }

    /** A message to a number that has no conversation yet. */
    private fun compose() {
        val field = EditText(this).apply {
            hint = "Phone number"
            inputType = InputType.TYPE_CLASS_PHONE
            isSingleLine = true
        }
        AlertDialog.Builder(this).setTitle("New message").setView(column(20).apply { addView(field) })
            .setPositiveButton("Next") { _, _ ->
                val n = field.text.toString().trim()
                if (n.isNotEmpty()) open(n, n, null)
            }.setNegativeButton("Cancel", null).show()
    }
}
