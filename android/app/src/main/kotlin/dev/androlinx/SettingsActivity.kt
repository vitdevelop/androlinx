package dev.androlinx

import android.app.Activity
import android.app.AlertDialog
import android.os.Bundle
import android.widget.EditText
import android.widget.LinearLayout

/** Choices that are made once: name, call sharing, the helper, staying reachable. */
class SettingsActivity : Activity() {
    private val e get() = App.engine
    private val onChange: () -> Unit = { refresh() }
    private lateinit var content: LinearLayout

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val root = column(16)
        root.addView(toolbar("Settings", { finish() }))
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
        val p = e.provider

        content.addView(section("This device"))
        content.addView(
            card(
                row(
                    column().apply {
                        addView(text("Name", 16f))
                        addView(text(e.name, 13f, dim = true))
                    }.weight(),
                    button("Rename", Btn.TEXT) { rename() },
                ),
            )
        )

        content.addView(section("Calls"))
        val calls = card()
        if (p.hasSim) {
            calls.addView(switchRow("Share this phone's calls", "Answer, place and talk on its calls from your paired devices.", p.wanted) { on ->
                if (on != p.wanted) p.setEnabled(on)
            })
            if (p.enabled) {
                calls.addView(switchRow("Share this phone's text messages", "Read and answer SMS from your paired devices. Needs the SMS permission.", SmsData.wanted(e)) { on ->
                    if (on != SmsData.wanted(e)) {
                        e.prefs.edit().putBoolean(SmsData.PREF, on).apply()
                        if (on && !e.hasPermission(android.Manifest.permission.READ_SMS)) {
                            requestPermissions(arrayOf(android.Manifest.permission.READ_SMS, android.Manifest.permission.SEND_SMS, android.Manifest.permission.RECEIVE_SMS), 5)
                        }
                        e.capsChanged()
                        e.changed()
                    }
                })
                calls.addView(
                    text(
                        if (p.control) "Hold, merge and key tones are available." else "Hold and merge become available after the helper has run once.",
                        13f, dim = true,
                    ).topMargin(4)
                )
            }
        } else {
            calls.addView(text("No SIM in this device", 16f))
            calls.addView(text("It uses the line of a paired phone: calls ring here and you can talk here. Insert a SIM and it also shares its own calls.", 13f, dim = true))
        }
        content.addView(calls)

        run {
            content.addView(section("Helper"))
            val adb = e.adb
            val h = card(
                text(if (e.helper.connected) "Running" else "Not running", 16f).apply {
                    setTextColor(tint(if (e.helper.connected) R.color.accent else R.color.warn))
                },
                text(
                    when {
                        !e.helper.connected && !p.hasSim -> "It notices what you copy, so that it is sent without opening this app. Android only allows that to the adb shell, so it must be started after each reboot."
                        !e.helper.connected -> "It carries call audio to your devices and notices what you copy. Android only allows that to the adb shell, so it must be started after each reboot."
                        !p.hasSim -> "Copied text is sent automatically."
                        e.helper.audioCap == "full" -> "Calls can be taken on your other devices, and copied text is sent automatically."
                        e.helper.audioCap == "listen" -> "Calls can be heard on your other devices, but you speak into this phone."
                        else -> "Copied text is sent automatically. This phone does not expose call audio."
                    },
                    13f, dim = true,
                ),
            )
            h.addView(
                text(
                    if (adb.paired) "This device can start it by itself, also after a reboot while on a Wi-Fi network where Wireless debugging was allowed."
                    else "Not set up to start without a computer: after a reboot it has to be started from one.",
                    13f, dim = true,
                ).topMargin(6)
            )
            if (!adb.paired && !adb.working) {
                h.addView(button("Set up starting from this device", Btn.TONAL) {
                    startActivity(android.content.Intent(this, MainActivity::class.java).putExtra(MainActivity.EXTRA_SETUP, true).addFlags(android.content.Intent.FLAG_ACTIVITY_CLEAR_TOP))
                    finish()
                }.topMargin(10))
            }
            adb.status?.let { h.addView(text(it, 13f).topMargin(6)) }
            if (adb.paired && !e.helper.connected && !adb.working) h.addView(button("Start now", Btn.PRIMARY) { adb.start() }.topMargin(10))
            content.addView(h)
        }

        content.addView(section("Stay reachable with the screen off"))
        val awake = card(text("Keeps the processor and Wi-Fi awake so calls reach this device while it is locked. Uses more battery.", 13f, dim = true))
        for ((key, label, default) in listOf(
            Triple(SyncService.PREF_CONNECTED, "While a paired device is connected", true),
            Triple(SyncService.PREF_CHARGING, "While charging", true),
            Triple(SyncService.PREF_ALWAYS, "Always", false),
        )) {
            awake.addView(switchRow(label, null, e.prefs.getBoolean(key, default)) { on ->
                e.prefs.edit().putBoolean(key, on).apply()
                e.changed()
            })
        }
        content.addView(awake)

        content.addView(section("About"))
        content.addView(
            card(
                text("AndroLinx ${packageManager.getPackageInfo(packageName, 0).versionName}", 16f),
                text("Device id ${e.identity.idHex.take(8)} · port ${Proto.PORT}", 13f, dim = true),
            )
        )
        content.addView(button("Exit AndroLinx", Btn.OUTLINE) { exit() }.topMargin(20))
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        e.capsChanged()
        refresh()
    }

    private fun exit() {
        AlertDialog.Builder(this).setTitle("Exit AndroLinx?")
            .setMessage("This device disconnects from your other devices: no clipboard, and its calls no longer reach them. It stays off, also after a restart, until you open AndroLinx again.")
            .setPositiveButton("Exit") { _, _ -> App.exit(this) }
            .setNegativeButton("Cancel", null).show()
    }

    private fun rename() {
        val field = EditText(this).apply {
            setText(e.name)
            isSingleLine = true
            setSelection(text.length)
        }
        val box = column(20).apply { addView(field) }
        AlertDialog.Builder(this).setTitle("Device name").setView(box)
            .setPositiveButton("Save") { _, _ ->
                field.text.toString().trim().takeIf { it.isNotEmpty() }?.let { e.rename(it) }
                refresh()
            }.setNegativeButton("Cancel", null).show()
    }
}
