package dev.androlinx

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/** Starts the service after boot and after an update. The process start already does the work. */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        if (!App.exited(ctx)) SyncService.start(ctx)
    }
}

/**
 * Scripting hook for `adb shell am broadcast -n dev.androlinx/.ControlReceiver`.
 * Guarded by the DUMP permission in the manifest, so only adb shell and the
 * system can use it. Extras: `cmd` plus the arguments of that command. The
 * resulting state is written to logcat as `STATUS {json}`.
 */
class ControlReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, i: Intent) {
        val e = App.engine
        val peer = i.getStringExtra("peer")?.let { e.findPeer(it) } ?: i.getStringExtra("id")?.let { e.findPeer(it) }
        when (i.getStringExtra("cmd")) {
            "connect" -> i.getStringExtra("addr")?.let { e.connect(it) }
            "pair" -> peer?.let { e.pair(it, i.getBooleanExtra("accept", true)) }
            "forget" -> peer?.let { e.forget(it) }
            "provider" -> e.provider.setEnabled(i.getBooleanExtra("on", true))
            "sim" -> {
                e.provider.simOverride = if (i.hasExtra("present")) i.getBooleanExtra("present", true) else null
                e.provider.refreshRole()
            }
            "exit" -> App.exit(ctx)
            "sms" -> when (i.getStringExtra("action")) {
                "send" -> e.messages.send(i.getStringExtra("to") ?: "", i.getStringExtra("text") ?: "") { err -> Log.i(TAG, "SMS_SEND " + (err ?: "ok")) }
                "threads" -> e.messages.threads { list, err -> Log.i(TAG, "SMS_THREADS " + (list?.length() ?: err)) }
            }
            "history" -> when (i.getStringExtra("action")) {
                "clear" -> e.clip.clearHistory()
                "use" -> e.clip.entries().getOrNull(i.getIntExtra("n", 1) - 1)?.let { e.clip.use(it) }
            }
            "discovery" -> {
                e.discoveryIgnored = !i.getBooleanExtra("on", true)
                e.refresh()
            }
            "name" -> i.getStringExtra("name")?.let { e.rename(it) }
            "clip" -> i.getStringExtra("text")?.let { e.clip.onLocal(it) }
            "call" -> {
                val target = peer ?: e.client.current()?.peer
                when (val action = i.getStringExtra("action")) {
                    "dial" -> e.client.dial(i.getStringExtra("number") ?: "", i.getBooleanExtra("audio", true))
                    "answer" -> target?.let { e.client.answer(it, i.getBooleanExtra("audio", true)) }
                    "reject" -> target?.let { e.client.reject(it) }
                    "hangup" -> target?.let { e.client.hangup(it) }
                    "hold", "unhold", "merge" -> e.client.current()?.let { e.client.act(it, action) }
                    else -> Log.w(TAG, "unknown call action $action")
                }
            }
            "audio" -> if (i.getBooleanExtra("on", true)) (peer ?: e.client.current()?.peer)?.let { e.client.requestAudio(it) } else e.client.releaseAudio()
            "adb" -> when (i.getStringExtra("action")) {
                "pair" -> e.adb.beginPairing()
                "code" -> i.getStringExtra("code")?.let { e.adb.pairWith(it) }
                "cancel" -> e.adb.cancelPairing()
                else -> e.adb.start()
            }
            "status", null -> Unit
            else -> Log.w(TAG, "unknown command")
        }
        e.provider.start()
        val pending = goAsync()
        e.main.postDelayed({
            Log.i(TAG, "STATUS " + e.statusJson())
            pending.finish()
        }, 300)
    }
}
