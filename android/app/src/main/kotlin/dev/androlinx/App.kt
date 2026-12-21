package dev.androlinx

import android.app.Application
import android.content.Context
import android.content.Intent

class App : Application() {
    override fun onCreate() {
        super.onCreate()
        engine = Engine(this)
        // After "Exit" the app stays stopped, whatever starts its process
        // (boot, an update, the helper, a call), until it is opened again.
        if (exited(this)) return
        engine.start()
        SyncService.start(this)
    }

    companion object {
        lateinit var engine: Engine
            private set

        private const val PREF_EXITED = "exited"

        fun exited(ctx: Context): Boolean = prefs(ctx).getBoolean(PREF_EXITED, false)

        private fun prefs(ctx: Context) = ctx.getSharedPreferences("app", Context.MODE_PRIVATE)

        /** The user opened the app: run again if it was exited. */
        fun resume(ctx: Context) {
            if (exited(ctx)) {
                prefs(ctx).edit().putBoolean(PREF_EXITED, false).commit()
                engine.start()
                engine.helper.wake()
            }
            SyncService.start(ctx)
        }

        /**
         * Stops everything: connections to the paired devices, the
         * notification, the locks, the helper's link (the helper itself only
         * waits, so that opening the app brings everything back).
         */
        fun exit(ctx: Context) {
            prefs(ctx).edit().putBoolean(PREF_EXITED, true).commit()
            // Call audio carried to or from another device comes back first;
            // the messages go out in the moment before the process ends.
            engine.goodbye()
            engine.helper.park()
            ctx.stopService(Intent(ctx, SyncService::class.java))
            ctx.getSystemService(android.app.NotificationManager::class.java).cancelAll()
            ctx.getSystemService(android.app.ActivityManager::class.java).appTasks.forEach { runCatching { it.finishAndRemoveTask() } }
            // A moment for the helper to get the message and the screens to close.
            android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({
                android.os.Process.killProcess(android.os.Process.myPid())
            }, 400)
        }
    }
}
