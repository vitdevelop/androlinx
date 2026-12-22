package dev.androlinx

import android.app.Activity
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.text.InputType
import android.text.format.DateUtils
import android.view.Gravity
import android.view.ViewGroup
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Toast
import org.json.JSONArray

/** One conversation on the paired phone, with a field to answer through the phone. */
class ThreadActivity : Activity() {
    private val e get() = App.engine
    private lateinit var address: String
    private var thread: String? = null
    private lateinit var content: LinearLayout
    private lateinit var scroll: ScrollView
    private lateinit var field: EditText
    private var shown = -1
    private var seen = -1
    private val onChange: () -> Unit = { if (e.messages.received != seen) load() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        App.resume(this)
        address = intent.getStringExtra(EXTRA_ADDRESS).orEmpty()
        thread = intent.getStringExtra(EXTRA_THREAD)
        val name = intent.getStringExtra(EXTRA_NAME).orEmpty().ifEmpty { address }

        val root = column(16)
        root.addView(
            toolbar(name, { finish() }).apply {
                if (name != address) addView(text(address, 13f, dim = true))
            }
        )
        content = column()
        scroll = ScrollView(this).apply { addView(content) }
        root.addView(scroll, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f).apply { topMargin = dp(8) })

        field = EditText(this).apply {
            hint = "Text message"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            maxLines = 4
            textSize = 16f
            setTextColor(tint(R.color.text))
            setHintTextColor(tint(R.color.dim))
            background = GradientDrawable().apply { setColor(tint(R.color.surface)); cornerRadius = dp(22).toFloat() }
            setPadding(dp(16), dp(10), dp(16), dp(10))
        }
        val send = roundButton(R.drawable.ic_send, null, tint(R.color.accent), tint(R.color.on_accent), 48) { send() }
        root.addView(
            if (SmsData.canAnswer(address)) row(field.weight(), send.startMargin(8)).apply { gravity = Gravity.BOTTOM }
            else text("This sender has no number, so there is no way to answer.", 13f, dim = true),
            LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(8) },
        )
        setScreen(root, scroll = false)
    }

    override fun onStart() {
        super.onStart()
        e.messages.seen(address)
        e.addListener(onChange)
        load()
    }

    override fun onStop() {
        e.removeListener(onChange)
        super.onStop()
    }

    private fun digits(s: String) = s.filter { it.isDigit() }.takeLast(9)

    private fun load() {
        seen = e.messages.received
        val id = thread
        if (id == null) {
            // Opened by number: find its conversation, if there is one.
            e.messages.threads { l, error ->
                if (l == null) return@threads note(error ?: "failed")
                val mine = digits(address)
                val hit = (0 until l.length()).map { l.getJSONObject(it) }.firstOrNull {
                    val a = it.optString("address")
                    a == address || (mine.length >= 6 && digits(a) == mine)
                }
                if (hit == null) {
                    if (shown <= 0) note("No messages with this number yet.")
                } else {
                    thread = hit.optString("thread")
                    load()
                }
            }
            return
        }
        e.messages.thread(id) { l, error -> if (l != null) show(l) else if (shown < 0) note(error ?: "failed") }
    }

    private fun note(s: String) {
        content.removeAllViews()
        content.addView(card(text(s, 15f, dim = true)))
        shown = 0
    }

    private fun show(l: JSONArray) {
        if (l.length() == shown) return
        shown = l.length()
        content.removeAllViews()
        if (shown == 0) return note("No messages with this number yet.")
        var day = ""
        for (i in 0 until l.length()) {
            val m = l.getJSONObject(i)
            val out = m.optBoolean("out")
            val time = m.optLong("time")
            val d = DateUtils.formatDateTime(this, time, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_MONTH)
            if (d != day) {
                day = d
                content.addView(text(d, 12f, dim = true).apply { gravity = Gravity.CENTER; setPadding(0, dp(12), 0, dp(4)) })
            }
            val failed = m.optBoolean("failed")
            val bubble = column().apply {
                setPadding(dp(14), dp(8), dp(14), dp(8))
                background = GradientDrawable().apply {
                    setColor(tint(if (out) R.color.accent else R.color.surface))
                    cornerRadius = dp(18).toFloat()
                }
                addView(text(m.optString("text"), 15f).apply {
                    if (out) setTextColor(tint(R.color.on_accent))
                    setTextIsSelectable(true)
                })
                addView(
                    text((if (failed) "Not sent · " else "") + DateUtils.formatDateTime(this@ThreadActivity, time, DateUtils.FORMAT_SHOW_TIME), 11f, dim = !out).apply {
                        if (out) setTextColor(tint(R.color.on_accent))
                        alpha = 0.8f
                    }
                )
            }
            // A bubble takes at most four fifths of the width, on the sender's side.
            val line = LinearLayout(this).apply {
                gravity = if (out) Gravity.END else Gravity.START
                setPadding(if (out) resources.displayMetrics.widthPixels / 6 else 0, dp(3), if (out) 0 else resources.displayMetrics.widthPixels / 6, dp(3))
                addView(bubble, LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT))
            }
            content.addView(line)
        }
        scroll.post { scroll.fullScroll(ScrollView.FOCUS_DOWN) }
    }

    private fun send() {
        val text = field.text.toString().trim()
        if (text.isEmpty() || address.isEmpty()) return
        field.isEnabled = false
        e.messages.send(address, text) { error ->
            field.isEnabled = true
            if (error == null) {
                field.setText("")
                // The phone stores it a moment after sending.
                content.postDelayed({ load() }, 600)
                content.postDelayed({ load() }, 2500)
            } else {
                Toast.makeText(this, "${e.messages.notSent(error)}: $error", Toast.LENGTH_LONG).show()
            }
        }
    }

    companion object {
        const val EXTRA_ADDRESS = "address"
        const val EXTRA_NAME = "name"
        const val EXTRA_THREAD = "thread"
    }
}
