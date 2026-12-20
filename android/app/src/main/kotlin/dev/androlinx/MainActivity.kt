package dev.androlinx

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Uri
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Toast
import java.net.Inet4Address

/**
 * Home: what this device is, anything that needs the user's attention
 * (pairing requests, missing permissions, the helper), the two things done
 * by hand (phone, clipboard) and the paired devices. Everything else lives
 * in [SettingsActivity].
 */
class MainActivity : Activity() {
    private val e get() = App.engine
    private val onChange: () -> Unit = { refresh() }

    private lateinit var content: LinearLayout
    private lateinit var addBox: LinearLayout
    private var showSetup = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        App.resume(this)
        if (intent?.getBooleanExtra(EXTRA_SETUP, false) == true) showSetup = true

        val root = column(16)
        root.addView(toolbar("AndroLinx", null, iconButton(R.drawable.ic_settings, "Settings") {
            startActivity(Intent(this, SettingsActivity::class.java))
        }))
        content = column()
        root.addView(content)

        // Kept out of the part that is rebuilt on every change, or typing would be lost.
        val addr = EditText(this).apply {
            hint = "192.168.1.20"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            isSingleLine = true
        }
        addBox = card(
            text("Add a device by address", 16f, bold = true),
            text("Only needed when a device does not show up by itself. Its address is shown in its own AndroLinx.", 13f, dim = true),
            row(addr.weight(), button("Connect", Btn.PRIMARY) {
                val a = addr.text.toString().trim()
                if (a.isNotEmpty()) {
                    e.connect(a)
                    addr.setText("")
                    addBox.visibility = View.GONE
                }
            }.startMargin(8)).topMargin(8),
        )
        addBox.visibility = View.GONE
        root.addView(addBox)

        setScreen(root, scroll = true) { e.refresh() }
    }

    override fun onStart() {
        super.onStart()
        e.addListener(onChange)
        e.provider.refreshRole()
        refresh()
    }

    override fun onStop() {
        e.removeListener(onChange)
        super.onStop()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        // Opening the app is also a way to push whatever was just copied.
        if (hasFocus) e.clip.readLocal()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        e.provider.start()
        // What was granted may add to what this device offers (text messages).
        e.capsChanged()
        SyncService.start(this)
        refresh()
    }

    private fun wanted(): List<String> {
        val p = mutableListOf(Manifest.permission.POST_NOTIFICATIONS, Manifest.permission.RECORD_AUDIO)
        if (e.provider.enabled) {
            p += listOf(
                Manifest.permission.READ_PHONE_STATE, Manifest.permission.READ_CALL_LOG, Manifest.permission.READ_CONTACTS,
                Manifest.permission.ANSWER_PHONE_CALLS, Manifest.permission.CALL_PHONE,
            )
            if (SmsData.wanted(e)) p += listOf(Manifest.permission.READ_SMS, Manifest.permission.SEND_SMS, Manifest.permission.RECEIVE_SMS)
        }
        return p
    }

    private fun addresses(): String {
        val cm = getSystemService(ConnectivityManager::class.java)
        val ips = cm.getLinkProperties(cm.activeNetwork)?.linkAddresses?.map { it.address }?.filterIsInstance<Inet4Address>()
            ?.mapNotNull { it.hostAddress } ?: emptyList()
        return if (ips.isEmpty()) "Not on a network" else ips.joinToString(", ")
    }

    private fun refresh() {
        content.removeAllViews()
        identity()
        callBanner()
        attention()
        actions()
        devices()
    }

    private fun identity() {
        val p = e.provider
        val role = when {
            p.enabled -> "Phone · shares its calls with your devices"
            p.hasSim -> "Phone · call sharing is switched off"
            else -> "No SIM · uses your phone's line"
        }
        val badge = roundButton(if (p.hasSim) R.drawable.ic_phone_device else R.drawable.ic_computer, null, tint(R.color.accent), tint(R.color.on_accent), 48) {}
        badge.getChildAt(0).isClickable = false
        val texts = column().apply {
            addView(text(e.name, 18f, bold = true))
            addView(text(role, 14f, dim = true))
            addView(text(addresses(), 13f, dim = true))
        }
        content.addView(card(row(badge, texts.weight().startMargin(14))))
    }

    private fun callBanner() {
        val call = e.client.current() ?: return
        val line = when (call.state) {
            "ringing" -> "Incoming call"
            "dialing" -> "Calling…"
            "held" -> "Call on hold"
            else -> "Call in progress"
        }
        val c = card(
            row(
                icon(R.drawable.ic_call, tint(R.color.on_accent)),
                column().apply {
                    addView(text(call.who, 17f, bold = true).apply { setTextColor(tint(R.color.on_accent)) })
                    addView(text("$line · via ${call.peerName}", 13f).apply { setTextColor(tint(R.color.on_accent)) })
                }.weight().startMargin(14),
            )
        )
        c.backgroundTintList = android.content.res.ColorStateList.valueOf(tint(R.color.accent))
        c.onTap { startActivity(Intent(this, CallActivity::class.java)) }
        c.pressEffect(0.97f)
        content.addView(c)
    }

    /** Cards that only exist while something has to be done. */
    private fun attention() {
        for (p in e.pairing()) {
            val buttons = if (p.accepted) {
                text("Waiting for the other device to accept…", 14f, dim = true)
            } else {
                row(
                    button("Accept", Btn.PRIMARY) { e.pair(p.id, true) }.weight(),
                    button("Reject", Btn.TONAL) { e.pair(p.id, false) }.weight().startMargin(10),
                )
            }
            content.addView(
                card(
                    text("${p.name.ifEmpty { "A device" }} wants to pair", 16f, bold = true),
                    text(p.code.chunked(3).joinToString(" "), 34f, bold = true).apply { letterSpacing = 0.1f },
                    text("Accept only if the other device shows the same code.", 13f, dim = true),
                    buttons.topMargin(10),
                )
            )
        }

        val missing = wanted().filter { !e.hasPermission(it) }
        if (missing.isNotEmpty()) {
            val names = missing.joinToString(", ") {
                when (it) {
                    Manifest.permission.POST_NOTIFICATIONS -> "notifications"
                    Manifest.permission.RECORD_AUDIO -> "microphone"
                    Manifest.permission.READ_CONTACTS -> "contacts"
                    Manifest.permission.READ_CALL_LOG -> "call log"
                    Manifest.permission.READ_SMS, Manifest.permission.SEND_SMS, Manifest.permission.RECEIVE_SMS -> "text messages"
                    else -> "phone"
                }
            }.split(", ").distinct().joinToString(", ")
            content.addView(
                card(
                    text("Permissions needed", 16f, bold = true),
                    text("AndroLinx needs access to: $names.", 14f, dim = true),
                    button("Grant", Btn.PRIMARY) { requestPermissions(missing.toTypedArray(), 1) }.topMargin(10),
                )
            )
        }

        if (!getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)) {
            content.addView(
                card(
                    text("Allow running in the background", 16f, bold = true),
                    text("Otherwise Android cuts the connection when the screen goes off, and calls from your other devices wait until you unlock.", 14f, dim = true),
                    button("Allow", Btn.PRIMARY) {
                        @Suppress("BatteryLife")
                        runCatching { startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName"))) }
                    }.topMargin(10),
                )
            )
        }

        // Also while the helper runs, when the user asked to set up starting it from the phone.
        // On every device: a tablet without a SIM needs the helper too, to send what is copied.
        if (!e.helper.connected || showSetup || e.adb.pairing) helperCard()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.getBooleanExtra(EXTRA_SETUP, false)) {
            showSetup = true
            refresh()
        }
    }

    private fun helperCard() {
        val adb = e.adb
        val c = if (e.helper.connected) card(
            text("Start the helper from this device", 16f, bold = true),
            text("The helper is running. After this setup the device starts it by itself after a reboot, without a computer.", 14f, dim = true),
        ) else card(
            text("Helper is not running", 16f, bold = true),
            text(
                if (e.provider.enabled) "Until it runs, calls can be answered and placed from your other devices but you talk on this phone, and copied text is only sent when you open this app."
                else "Until it runs, text copied here is only sent when you open this app. Calls and messages work without it.",
                14f, dim = true,
            ),
        )
        if (e.helper.connected && adb.paired) {
            c.addView(text("Done: this device can start the helper by itself.", 14f).apply { setTextColor(tint(R.color.accent)) }.topMargin(8))
            c.addView(button("Close", Btn.TEXT) {
                showSetup = false
                refresh()
            })
            content.addView(c)
            return
        }
        adb.status?.let { c.addView(text(it, 14f).apply { setTextColor(tint(if (adb.working) R.color.accent else R.color.warn)) }.topMargin(8)) }
        when {
            adb.paired -> if (!adb.working) c.addView(button("Start helper", Btn.PRIMARY) { adb.start() }.topMargin(10))
            showSetup || adb.pairing -> {
                c.addView(text("One-time setup, no computer needed:", 14f, bold = true).topMargin(10))
                c.addView(text("1. Connect to Wi-Fi. In Developer options, turn on Wireless debugging.", 14f))
                c.addView(text("2. Open Wireless debugging and tap \"Pair device with pairing code\".", 14f))
                c.addView(text("3. Pull down the notifications, tap \"Enter code\" on the AndroLinx notification and type the 6-digit code. Keep the pairing dialog open while you do.", 14f))
                c.addView(text("If the notification keeps saying \"Set up the helper\", type the port and the code that the dialog shows, like 37123 123456.", 13f, dim = true).topMargin(4))
                c.addView(button("Open Developer options", Btn.PRIMARY) {
                    if (!e.hasPermission(Manifest.permission.POST_NOTIFICATIONS)) {
                        requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 3)
                        return@button
                    }
                    adb.beginPairing()
                    if (!AdbStarter.openDeveloperOptions(this)) {
                        Toast.makeText(this, "Developer options are off: Settings › About phone › tap Build number 7 times", Toast.LENGTH_LONG).show()
                    }
                }.topMargin(10))
                if (adb.pairing) c.addView(button("Cancel", Btn.TEXT) { adb.cancelPairing() })
                else if (e.helper.connected) c.addView(button("Not now", Btn.TEXT) {
                    showSetup = false
                    refresh()
                })
            }
            else -> {
                c.addView(button("Set up on this device", Btn.PRIMARY) {
                    showSetup = true
                    refresh()
                }.topMargin(10))
                c.addView(text("Or from a computer with this device on adb: androlinx helper", 13f, dim = true).topMargin(6))
            }
        }
        content.addView(c)
    }

    private fun tile(res: Int, title: String, sub: String, onClick: () -> Unit): LinearLayout = card(
        icon(res, tint(R.color.accent), 28),
        text(title, 16f, bold = true).topMargin(10),
        text(sub, 13f, dim = true),
    ).apply {
        isClickable = true
        clipToOutline = true
        foreground = pressedState(null, android.graphics.drawable.ColorDrawable(PRESSED))
        onTap(onClick)
        pressEffect(0.97f)
    }

    private fun actions() {
        val tiles = ArrayList<View>()
        if (e.client.phone() != null) {
            tiles += tile(R.drawable.ic_dialpad, "Phone", "Keypad, contacts, recents") { startActivity(Intent(this, PhoneActivity::class.java)) }
        }
        if (e.messages.phone() != null) {
            tiles += tile(R.drawable.ic_message, "Messages", "The phone's text messages") { startActivity(Intent(this, MessagesActivity::class.java)) }
        }
        if (e.peers().any { it.connected }) {
            tiles += tile(R.drawable.ic_clipboard, "Send clipboard", if (e.helper.connected) "Sent automatically too" else "Send what you copied") {
                val ok = e.clip.readLocal()
                Toast.makeText(this, if (ok) "Clipboard sent" else "Clipboard is empty", Toast.LENGTH_SHORT).show()
            }
        }
        if (e.peers().isNotEmpty() || e.clip.entries().isNotEmpty()) {
            val n = e.clip.entries().size
            tiles += tile(R.drawable.ic_history, "Clipboard history", if (n == 0) "Nothing copied yet" else if (n == 1) "1 copied text" else "$n copied texts") {
                startActivity(Intent(this, ClipHistoryActivity::class.java))
            }
        }
        if (tiles.isEmpty()) return
        // Two to a row, so that the titles fit on a phone; a last one alone
        // takes the whole row.
        for (pair in tiles.chunked(2)) {
            val r = row().apply { gravity = Gravity.TOP }
            pair.forEachIndexed { i, t ->
                r.addView(t, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply {
                    topMargin = dp(10)
                    if (i > 0) marginStart = dp(10)
                })
            }
            content.addView(r)
        }
    }

    private fun devices() {
        content.addView(
            row(
                section("Devices").weight(),
                button("Add", Btn.TEXT) { addBox.visibility = if (addBox.visibility == View.VISIBLE) View.GONE else View.VISIBLE }.apply {
                    layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(10) }
                },
            )
        )
        val list = column()
        fun line(dotColor: Int, title: String, sub: String, action: View) {
            if (list.childCount > 0) {
                list.addView(View(this).apply { setBackgroundColor(tint(R.color.outline)) }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 1).apply {
                    topMargin = dp(10)
                    bottomMargin = dp(10)
                })
            }
            val texts = column().apply {
                addView(text(title, 16f))
                addView(text(sub, 13f, dim = true))
            }
            list.addView(row(dot(dotColor), texts.weight(), action))
        }
        for (p in e.peers()) {
            val kind = when (p.kind) {
                "linux" -> "Computer"
                "android" -> "Android"
                else -> p.kind.replaceFirstChar { it.uppercase() }
            }
            val name = p.name.ifEmpty { p.id.take(8) }
            line(
                tint(if (p.connected) R.color.accent else R.color.outline), name,
                listOf(if (p.connected) "Connected" else "Offline", kind).filter { it.isNotEmpty() }.joinToString(" · "),
                button("Forget", Btn.TEXT) {
                    AlertDialog.Builder(this).setMessage("Forget $name? To use it again you will have to pair it again.")
                        .setPositiveButton("Forget") { _, _ -> e.forget(p.id) }.setNegativeButton("Cancel", null).show()
                },
            )
        }
        for (p in e.nearby()) {
            line(tint(R.color.warn), p.name, "On this network · not paired", button("Pair", Btn.PRIMARY) { e.connect(p.addr) })
        }
        if (list.childCount == 0) {
            list.addView(text("No devices yet", 16f))
            list.addView(text("Start AndroLinx on your computer or another device on the same Wi-Fi. It appears here by itself; then tap Pair.", 14f, dim = true))
        }
        content.addView(card(list))
    }

    companion object {
        /** Open with the steps for starting the helper from the phone. */
        const val EXTRA_SETUP = "setup"
    }
}
