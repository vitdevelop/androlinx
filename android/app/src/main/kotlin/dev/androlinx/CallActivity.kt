package dev.androlinx

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.Chronometer
import android.widget.LinearLayout
import android.widget.Space

/**
 * The call screen for a call that is happening on a paired phone: who it is,
 * how long, and the controls (mute, keypad, speaker, hold, add a call, merge,
 * move the audio, hang up). A second call is listed above the controls.
 */
class CallActivity : Activity() {
    private val e get() = App.engine
    private val onChange: () -> Unit = { refresh() }
    private lateinit var root: LinearLayout
    private var pendingAnswer: String? = null
    private var keypad = false
    private var typed = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        root = column(24).apply { gravity = Gravity.CENTER_HORIZONTAL }
        // Fills the screen when there is room and scrolls when there is not
        // (a phone on its side, a large font): no control may end up off screen.
        setScreen(android.widget.ScrollView(this).apply {
            isFillViewport = true
            addView(root, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        }, scroll = false)
        handle(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    /** A number was just dialled from here: the phone reports the call a moment later. */
    private var dialing: String? = null
    private var dialUntil = 0L

    private fun handle(intent: Intent?) {
        intent?.getStringExtra(EXTRA_DIALING)?.let {
            dialing = it
            dialUntil = android.os.SystemClock.elapsedRealtime() + 8000
        }
        if (intent?.action == ACT_ANSWER) e.client.current()?.takeIf { it.state == "ringing" }?.let { answer(it.peer) }
    }

    /** This screen came up for a ringing call … */
    private var rang = false
    /** … and it was answered from this device. */
    private var answeredHere = false

    private fun answer(peer: String) {
        answeredHere = true
        if (e.hasPermission(Manifest.permission.RECORD_AUDIO)) {
            e.client.answer(peer)
        } else {
            pendingAnswer = peer
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        // Without the microphone the call is still answered; its audio stays on the phone.
        pendingAnswer?.let { e.client.answer(it) }
        pendingAnswer = null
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

    private fun spacer(weight: Float = 1f) = Space(this).apply { layoutParams = LinearLayout.LayoutParams(0, 0, weight).apply { width = 1 } }

    private fun grow() = View(this).apply { layoutParams = LinearLayout.LayoutParams(1, 0, 1f) }

    /** A round control; `on` draws it as switched on. */
    private fun control(res: Int, label: String, on: Boolean = false, onClick: () -> Unit) = roundButton(
        res, label, tint(if (on) R.color.accent else R.color.surface2), tint(if (on) R.color.on_accent else R.color.text), 64, onClick,
    )

    /**
     * The call controls as an even grid: every row has the same number of
     * places and fills from the left, so the controls stand in columns
     * whatever their number (no lone control centred above or below).
     */
    private fun grid(items: List<View>): LinearLayout {
        val cols = when (items.size) {
            0, 1, 2, 3 -> maxOf(items.size, 1)
            4 -> 2
            5, 6 -> 3
            else -> 4
        }
        val g = column()
        items.chunked(cols).forEachIndexed { i, line ->
            val r = row().apply { gravity = Gravity.TOP }
            for (v in line) r.addView(v, LinearLayout.LayoutParams(dp(CELL), ViewGroup.LayoutParams.WRAP_CONTENT))
            g.addView(r, LinearLayout.LayoutParams(dp(CELL * cols), ViewGroup.LayoutParams.WRAP_CONTENT).apply { if (i > 0) topMargin = dp(20) })
        }
        return g
    }

    private fun controls(vararg items: View?): LinearLayout {
        val r = row().apply { gravity = Gravity.CENTER or Gravity.TOP }
        for (v in items.filterNotNull()) r.addView(v, LinearLayout.LayoutParams(dp(96), ViewGroup.LayoutParams.WRAP_CONTENT))
        return r
    }

    private fun refresh() {
        val c = e.client
        val call = c.current()
        if (call == null) {
            val left = dialUntil - android.os.SystemClock.elapsedRealtime()
            val number = dialing
            if (number != null && left > 0) {
                root.removeAllViews()
                root.orientation = LinearLayout.VERTICAL
                root.gravity = Gravity.CENTER_HORIZONTAL
                root.addView(grow())
                root.addView(avatar("", 96))
                root.addView(text(number, 28f, bold = true).apply { gravity = Gravity.CENTER }.topMargin(16))
                root.addView(text("Calling…", 16f, dim = true).apply { gravity = Gravity.CENTER }.topMargin(6))
                root.addView(grow())
                root.postDelayed({ if (!isFinishing) refresh() }, left + 100)
            } else if (pendingAnswer == null) {
                finish()
            }
            return
        }
        dialing = null
        if (call.state == "ringing") {
            rang = true
        } else if (rang && !answeredHere && pendingAnswer == null && e.client.audioPeer != call.peer) {
            // It rang here and was answered on another device (or on the phone):
            // this screen only came up to ring, so it goes away. The call stays
            // in the notifications, from where it can still be taken over.
            finish()
            return
        }
        // Who and how long on one side, what can be done on the other: under
        // each other on an upright screen, side by side on a wide one.
        val info = column().apply { gravity = Gravity.CENTER_HORIZONTAL }
        val actions = column().apply { gravity = Gravity.CENTER_HORIZONTAL }
        val via = text("via ${call.peerName}", 13f, dim = true).apply { gravity = Gravity.CENTER }
        info.addView(avatar(if (call.conference) "" else call.who, 96))
        info.addView(text(call.who, 28f, bold = true).apply { gravity = Gravity.CENTER }.topMargin(16))
        if (!call.name.isNullOrEmpty() && call.number.isNotEmpty() && !call.conference) {
            info.addView(text(call.number, 15f, dim = true).apply { gravity = Gravity.CENTER })
        }

        if (call.state == "ringing") {
            info.addView(text("Incoming call", 16f, dim = true).apply { gravity = Gravity.CENTER }.topMargin(6))
            if (call.audioCap == "none") info.addView(text("The audio will stay on the phone", 13f, dim = true))
            actions.addView(
                controls(
                    roundButton(R.drawable.ic_call_end, "Decline", tint(R.color.danger), tint(R.color.on_accent), 72) { c.reject(call.peer) },
                    spacer(),
                    roundButton(R.drawable.ic_call, "Answer", tint(R.color.accent), tint(R.color.on_accent), 72) { answer(call.peer) },
                )
            )
            compose(via, info, actions)
            return
        }

        val here = c.audioPeer == call.peer
        val talking = here && c.audioOn
        val status = when {
            call.state == "dialing" -> "Calling…"
            call.state == "held" -> "On hold"
            talking && c.listenOnly -> "Listening here · speak into the phone"
            talking && c.muted -> "Muted"
            talking -> null
            here -> "Connecting audio…"
            c.audioReason != null -> "Audio is on the phone: ${c.audioReason}"
            else -> "Audio is on the phone"
        }
        val line = row().apply { gravity = Gravity.CENTER }
        if (c.since != 0L && call.state != "dialing") {
            line.addView(Chronometer(this).apply {
                base = c.since
                textSize = 16f
                setTextColor(tint(R.color.dim))
                start()
            })
        }
        if (status != null) {
            line.addView(text(if (line.childCount > 0) " · $status" else status, 16f, dim = true).apply { gravity = Gravity.CENTER })
        }
        info.addView(line.topMargin(6))

        // The other call, when there are two.
        for (other in c.all().filter { it !== call && it.peer == call.peer }) {
            val label = if (other.state == "held") "On hold" else if (other.state == "ringing") "Incoming" else "Other call"
            val buttons = row()
            if (other.state == "ringing") buttons.addView(button("Answer", Btn.PRIMARY) { c.act(other, "answer") })
            if ("unhold" in other.can) buttons.addView(button("Swap", Btn.TONAL) { c.act(other, "unhold") })
            buttons.addView(button("End", Btn.TEXT) { c.hangup(other.peer, other.id) })
            info.addView(
                card(
                    row(
                        avatar(other.who, 36),
                        column().apply {
                            addView(text(other.who, 16f))
                            addView(text(label, 13f, dim = true))
                        }.weight().startMargin(12),
                        buttons,
                    )
                ).topMargin(16)
            )
        }

        if (keypad) {
            val shown = text(typed.takeLast(24), 24f).apply {
                gravity = Gravity.CENTER
                minHeight = dp(40)
            }
            actions.addView(shown)
            for (keys in listOf("123", "456", "789", "*0#")) {
                val r = row().apply { gravity = Gravity.CENTER }
                for (k in keys) {
                    // Only the line of typed keys changes: rebuilding the
                    // screen would cut the key's pressed look short.
                    r.addView(dialKey(k, KEY_LETTERS[k].orEmpty()) {
                        c.dtmf(k)
                        typed += k
                        shown.text = typed.takeLast(24)
                    })
                }
                actions.addView(r.topMargin(10))
            }
            actions.addView(button("Hide keypad", Btn.TEXT) {
                keypad = false
                refresh()
            }.topMargin(8))
        } else {
            val mute = if (talking && !c.listenOnly) {
                control(if (c.muted) R.drawable.ic_mic_off else R.drawable.ic_mic, if (c.muted) "Unmute" else "Mute", c.muted) { c.setMuted(!c.muted) }
            } else null
            val keys = if (c.canSendTones) {
                control(R.drawable.ic_dialpad, "Keypad") {
                    keypad = true
                    refresh()
                }
            } else null
            val speaker = if (talking && c.canSwitchSpeaker) control(R.drawable.ic_speaker, "Speaker", c.speaker) { c.setSpeaker(!c.speaker) } else null
            val hold = when {
                "hold" in call.can -> control(R.drawable.ic_pause, "Hold") { c.act(call, "hold") }
                "unhold" in call.can -> control(R.drawable.ic_play, "Resume", true) { c.act(call, "unhold") }
                else -> null
            }
            val add = if (call.control && call.state == "active") {
                control(R.drawable.ic_add, "Add call") { startActivity(Intent(this, PhoneActivity::class.java)) }
            } else null
            val merge = if ("merge" in call.can) control(R.drawable.ic_merge, "Merge") { c.act(call, "merge") } else null
            val audio = when {
                talking -> control(R.drawable.ic_phone_device, "To phone") { c.releaseAudio() }
                !here && call.audioCap != "none" -> control(R.drawable.ic_speaker, "Talk here") { c.requestAudio(call.peer) }
                else -> null
            }
            actions.addView(
                grid(listOfNotNull(mute, keys, speaker, hold, add, merge, audio)),
                LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT),
            )
        }

        actions.addView(
            pillButton(R.drawable.ic_call_end, "End call", tint(R.color.danger), tint(R.color.on_accent)) { c.hangup(call.peer, call.id.takeIf { call.control }) },
            LinearLayout.LayoutParams(dp(CELL * 3 - 24), ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(28) },
        )
        compose(via, info, actions)
    }

    private fun compose(via: View, info: LinearLayout, actions: LinearLayout) {
        root.removeAllViews()
        val wide = resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE
        if (wide) {
            root.orientation = LinearLayout.HORIZONTAL
            root.gravity = Gravity.CENTER_VERTICAL
            info.addView(via.topMargin(12))
            root.addView(info, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            root.addView(actions, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        } else {
            root.orientation = LinearLayout.VERTICAL
            root.gravity = Gravity.CENTER_HORIZONTAL
            root.addView(via.topMargin(8))
            root.addView(grow())
            root.addView(info)
            root.addView(grow())
            root.addView(actions)
            root.addView(Space(this), LinearLayout.LayoutParams(1, dp(24)))
        }
    }

    companion object {
        const val ACT_ANSWER = "dev.androlinx.ANSWER"
        const val EXTRA_DIALING = "dialing"
        /** Width of one place in the grid of controls, dp. */
        const val CELL = 96
    }
}
