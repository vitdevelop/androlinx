package dev.androlinx

import android.app.Activity
import android.os.Bundle
import android.text.TextUtils
import android.text.format.DateUtils
import android.widget.LinearLayout
import android.widget.Toast

/**
 * What was copied here and on the paired devices. Tapping an entry copies it
 * again, on this device and on the others.
 */
class ClipHistoryActivity : Activity() {
    private val e get() = App.engine
    private val onChange: () -> Unit = { refresh() }
    private lateinit var content: LinearLayout
    private lateinit var clear: android.view.View

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        App.resume(this)
        val root = column(16)
        clear = button("Clear", Btn.TEXT) { e.clip.clearHistory() }
        root.addView(toolbar("Clipboard", { finish() }, clear))
        content = column()
        root.addView(content)
        setScreen(root, scroll = true)
    }

    override fun onStart() {
        super.onStart()
        e.addListener(onChange)
        refresh()
    }

    override fun onStop() {
        e.removeListener(onChange)
        super.onStop()
    }

    private fun refresh() {
        content.removeAllViews()
        val list = e.clip.entries()
        clear.visibility = if (list.isEmpty()) android.view.View.INVISIBLE else android.view.View.VISIBLE
        if (list.isEmpty()) {
            content.addView(
                card(
                    text("Nothing copied yet", 16f),
                    text(
                        "Text copied on this device or on a paired one appears here. The list is kept only while AndroLinx runs, and text marked as sensitive, such as passwords from a password manager, is left out.",
                        13f, dim = true,
                    ),
                )
            )
            return
        }
        for (c in list) {
            val from = if (c.from.isEmpty()) "This device" else c.from
            val time = DateUtils.getRelativeTimeSpanString(c.time, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS)
            val item = card(
                text(c.text.trim(), 15f).apply {
                    maxLines = 4
                    ellipsize = TextUtils.TruncateAt.END
                },
                text("$from · $time", 12f, dim = true).topMargin(4),
            ).apply {
                isClickable = true
                clipToOutline = true
                foreground = pressedState(null, android.graphics.drawable.ColorDrawable(PRESSED))
                pressEffect(0.98f)
                onTap {
                    e.clip.use(c)
                    Toast.makeText(this@ClipHistoryActivity, "Copied here and on your devices", Toast.LENGTH_SHORT).show()
                }
            }
            content.addView(item)
        }
    }
}
