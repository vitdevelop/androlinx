package dev.androlinx

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.widget.Toast

/**
 * Invisible activity that sends text to the other devices: either text shared
 * to it, or the current clipboard, which an app may only read while focused.
 */
class ClipActivity : Activity() {
    private var done = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        App.resume(this)
        if (intent?.action == Intent.ACTION_SEND) {
            intent.getStringExtra(Intent.EXTRA_TEXT)?.let {
                App.engine.clip.onLocal(it)
                Toast.makeText(this, "Sent to your devices", Toast.LENGTH_SHORT).show()
            }
            done = true
            finish()
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || done) return
        done = true
        val ok = App.engine.clip.readLocal()
        Toast.makeText(this, if (ok) "Clipboard sent to your devices" else "Clipboard is empty", Toast.LENGTH_SHORT).show()
        finish()
    }
}
