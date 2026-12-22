package dev.androlinx

import android.Manifest
import android.app.Activity
import android.os.Bundle
import android.text.Editable
import android.text.TextWatcher
import android.text.format.DateUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.TextView
import android.widget.Toast
import org.json.JSONArray

/**
 * Keypad, contacts and recent calls of the paired phone, for a device that
 * uses the phone's line (a tablet). The lists are read from the phone.
 */
class PhoneActivity : Activity() {
    private val e get() = App.engine
    private val onChange: () -> Unit = { onState() }

    private class Line(val title: String, val sub: String, val number: String, val search: String, val name: String = "", val missed: Boolean = false)

    private lateinit var field: EditText
    private lateinit var pages: List<View>
    private lateinit var tabs: List<TextView>
    private val contacts = Lines()
    private val recents = Lines()
    private var loaded = false
    private var hadCall = false

    private inner class Lines : BaseAdapter() {
        var all: List<Line> = emptyList()
        var shown: List<Line> = emptyList()
        var note: String? = "Loading…"

        fun filter(needle: String) {
            val n = needle.trim().lowercase()
            val digits = n.filter { it.isDigit() }
            val numeric = digits.isNotEmpty() && n.none { it.isLetter() }
            shown = if (n.isEmpty()) all else all.filter {
                it.search.contains(n) || (numeric && it.number.filter(Char::isDigit).contains(digits))
            }
            notifyDataSetChanged()
        }

        override fun getCount() = if (note != null) 1 else shown.size
        override fun getItem(position: Int): Any? = shown.getOrNull(position)
        override fun getItemId(position: Int) = position.toLong()
        override fun isEnabled(position: Int) = note == null

        override fun getView(position: Int, convertView: View?, parent: ViewGroup?): View {
            val n = note
            if (n != null) return column(16).apply { addView(text(n, dim = true)) }
            val l = shown[position]
            val texts = column().apply {
                addView(text(l.title, 16f).apply {
                    isSingleLine = true
                    if (l.missed) setTextColor(tint(R.color.danger))
                })
                addView(text(l.sub, 13f, dim = true).apply { isSingleLine = true })
            }
            return row(avatar(l.name, 40), texts.weight().startMargin(14), icon(R.drawable.ic_call, tint(R.color.accent), 22)).apply {
                setPadding(dp(4), dp(10), dp(8), dp(10))
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val root = column(16)
        root.addView(toolbar("Phone", { finish() }))

        tabs = listOf("Keypad", "Contacts", "Recents").mapIndexed { i, name -> button(name, Btn.TONAL) { show(i) } }
        val bar = row()
        tabs.forEachIndexed { i, t -> bar.addView(t.weight().apply { if (i > 0) startMargin(8) }) }
        root.addView(bar.topMargin(4))

        field = EditText(this).apply {
            hint = "Number or name"
            isSingleLine = true
            textSize = 26f
            gravity = Gravity.CENTER
            background = null
            setTextColor(tint(R.color.text))
            setHintTextColor(tint(R.color.dim))
            // The keypad is on the screen; the keyboard comes up only when the field is tapped.
            showSoftInputOnFocus = true
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
                override fun afterTextChanged(s: Editable?) {
                    val t = s?.toString().orEmpty()
                    contacts.filter(t)
                    recents.filter(t)
                    // Typing a name is a search in the contacts.
                    if (t.any { it.isLetter() } && pages[0].visibility == View.VISIBLE) show(1)
                }
            })
        }
        root.addView(field.topMargin(12))

        val pad = column().apply { gravity = Gravity.CENTER_HORIZONTAL or Gravity.BOTTOM }
        val letters = KEY_LETTERS + ('0' to "+")
        for (keys in listOf("123", "456", "789", "*0#")) {
            val r = row().apply { gravity = Gravity.CENTER }
            for (k in keys) r.addView(key(k, letters[k].orEmpty()))
            pad.addView(r.topMargin(12))
        }
        val last = row().apply { gravity = Gravity.CENTER }
        last.addView(View(this), LinearLayout.LayoutParams(dp(96), 1))
        last.addView(
            roundButton(R.drawable.ic_call, null, tint(R.color.accent), tint(R.color.on_accent), 72) { call(field.text.toString()) }
                .apply { getChildAt(0).contentDescription = "Call" },
            LinearLayout.LayoutParams(dp(96), ViewGroup.LayoutParams.WRAP_CONTENT),
        )
        val erase = roundButton(R.drawable.ic_backspace, null, 0, tint(R.color.dim), 56) {
            val t = field.text
            if (t.isNotEmpty()) t.delete(t.length - 1, t.length)
        }
        erase.getChildAt(0).contentDescription = "Delete"
        erase.getChildAt(0).setOnLongClickListener {
            field.setText("")
            true
        }
        last.addView(erase, LinearLayout.LayoutParams(dp(96), ViewGroup.LayoutParams.WRAP_CONTENT))
        pad.addView(last.topMargin(20))
        pad.addView(View(this), LinearLayout.LayoutParams(1, dp(16)))

        fun list(lines: Lines) = ListView(this).apply {
            adapter = lines
            divider = null
            // An even highlight under the pressed row instead of a ripple.
            selector = pressedState(null, android.graphics.drawable.GradientDrawable().apply { setColor(PRESSED); cornerRadius = dp(12).toFloat() })
            setOnItemClickListener { _, _, pos, _ -> lines.shown.getOrNull(pos)?.let { call(it.number) } }
        }
        // Pulling a list down reads it from the phone again.
        // The keypad scrolls when the screen is too short for it (a phone on its side).
        val padPage = android.widget.ScrollView(this).apply {
            isFillViewport = true
            addView(pad, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        }
        pages = listOf(padPage, refreshable(list(contacts)) { load("contacts") }, refreshable(list(recents)) { load("call_log") })
        for (p in pages) root.addView(p, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f).apply { topMargin = dp(8) })
        setScreen(root, scroll = false)
        show(0)
    }

    /** A round key; holding 0 types "+". */
    private fun key(k: Char, sub: String): View =
        dialKey(k, sub, if (k == '0') ({ press('+') }) else null) { press(k) }

    private fun show(page: Int) {
        pages.forEachIndexed { i, v -> v.visibility = if (i == page) View.VISIBLE else View.GONE }
        tabs.forEachIndexed { i, b ->
            b.backgroundTintList = android.content.res.ColorStateList.valueOf(tint(if (i == page) R.color.accent else R.color.surface2))
            b.setTextColor(tint(if (i == page) R.color.on_accent else R.color.text))
        }
    }

    private fun press(k: Char) {
        if (k != '+') e.client.dtmf(k)
        field.append(k.toString())
    }

    private fun call(text: String) {
        // A name calls the first contact it matches.
        val number = if (text.any { it.isLetter() }) contacts.shown.firstOrNull()?.number.orEmpty() else text
        // An extension ("5550101,12") is not part of the number to call.
        val n = number.substringBefore(',').substringBefore(';').filter { it.isDigit() || it in "+*#" }
        if (n.isEmpty()) return
        if (!e.hasPermission(Manifest.permission.RECORD_AUDIO)) requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 2)
        if (e.client.dial(n)) {
            field.setText("")
            show(0)
            // The call screen takes over: who is being called, and the controls.
            startActivity(android.content.Intent(this, CallActivity::class.java).putExtra(CallActivity.EXTRA_DIALING, n))
        } else {
            Toast.makeText(this, "No paired phone is connected", Toast.LENGTH_SHORT).show()
        }
    }

    private fun load(what: String) {
        e.client.query(what) { list, error ->
            val lines = if (what == "contacts") contacts else recents
            if (list == null) {
                // Keep what is already shown; only explain an empty list.
                if (lines.all.isEmpty()) lines.note = error
            } else {
                lines.all = if (what == "contacts") contactLines(list) else recentLines(list)
                lines.note = if (lines.all.isEmpty()) (if (what == "contacts") "No contacts with phone numbers." else "No calls yet.") else null
                loaded = true
            }
            lines.filter(field.text.toString())
        }
    }

    private fun contactLines(list: JSONArray): List<Line> {
        val out = ArrayList<Line>()
        val items = (0 until list.length()).map { list.getJSONObject(it) }.sortedBy { !it.optBoolean("starred") }
        for (c in items) {
            val name = c.optString("name")
            val numbers = c.optJSONArray("numbers") ?: continue
            for (i in 0 until numbers.length()) {
                val n = numbers.getJSONObject(i)
                val number = n.optString("n")
                val type = n.optString("type")
                val star = if (c.optBoolean("starred")) "★ " else ""
                out.add(Line(star + name, if (type.isEmpty()) number else "$number · $type", number, name.lowercase(), name))
            }
        }
        return out
    }

    private fun recentLines(list: JSONArray): List<Line> = (0 until list.length()).map { i ->
        val c = list.getJSONObject(i)
        val number = c.optString("number")
        val name = c.optString("name")
        val kind = when (c.optString("type")) {
            "in" -> "↙ incoming"
            "out" -> "↗ outgoing"
            "missed" -> "↙ missed"
            "rejected" -> "✕ declined"
            "blocked" -> "✕ blocked"
            "voicemail" -> "voicemail"
            else -> "call"
        }
        val time = DateUtils.getRelativeTimeSpanString(c.optLong("time"), System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS)
        val secs = c.optLong("duration")
        var sub = "$kind · $time"
        if (secs > 0) sub += " · " + DateUtils.formatElapsedTime(secs)
        if (name.isNotEmpty() && number.isNotEmpty()) sub = "$number · $sub"
        Line(name.ifEmpty { number.ifEmpty { "Unknown number" } }, sub, number, name.lowercase(), name, c.optString("type") == "missed")
    }

    private fun onState() {
        if (!loaded && e.client.phone() != null) {
            load("contacts")
            load("call_log")
        }
        // A finished call is in the phone's log a moment later.
        val inCall = e.client.current() != null
        if (hadCall && !inCall) field.postDelayed({ load("call_log") }, 2000)
        hadCall = inCall
    }

    override fun onStart() {
        super.onStart()
        e.addListener(onChange)
        loaded = false
        load("contacts")
        load("call_log")
    }

    override fun onStop() {
        e.removeListener(onChange)
        super.onStop()
    }
}
