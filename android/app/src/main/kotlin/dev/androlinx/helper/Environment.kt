/*
 * The technique in this file (a fake application environment for a process
 * started with app_process as the shell user) is adapted from scrcpy,
 * https://github.com/Genymobile/scrcpy (server/.../FakeContext.java and
 * Workarounds.java), Copyright (C) 2018 Genymobile, Copyright (C) 2018-2026
 * Romain Vimont, licensed under the Apache License, Version 2.0.
 */
package dev.androlinx.helper

import android.annotation.SuppressLint
import android.app.Application
import android.app.Instrumentation
import android.content.AttributionSource
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.ApplicationInfo
import android.os.Process

const val SHELL_PACKAGE = "com.android.shell"

/**
 * A process started with `app_process` has no Application and no Context.
 * Framework classes such as ClipboardManager and AudioRecord need both, so
 * this builds a minimal ActivityThread and a Context that identifies itself
 * as the shell package, which is what the shell uid is allowed to claim.
 */
@SuppressLint("PrivateApi", "DiscouragedPrivateApi", "SoonBlockedPrivateApi", "BlockedPrivateApi")
object Environment {
    private val activityThreadClass = Class.forName("android.app.ActivityThread")
    private val activityThread: Any

    init {
        val ctor = activityThreadClass.getDeclaredConstructor()
        ctor.isAccessible = true
        activityThread = ctor.newInstance()
        field(activityThreadClass, "sCurrentActivityThread").set(null, activityThread)
        field(activityThreadClass, "mSystemThread").setBoolean(activityThread, true)
    }

    val context: FakeContext by lazy {
        optional("configuration controller") {
            val cc = Class.forName("android.app.ConfigurationController")
            val internal = Class.forName("android.app.ActivityThreadInternal")
            val ctor = cc.getDeclaredConstructor(internal)
            ctor.isAccessible = true
            field(activityThreadClass, "mConfigurationController").set(activityThread, ctor.newInstance(activityThread))
        }
        optional("app info") {
            val bindData = Class.forName("android.app.ActivityThread\$AppBindData")
            val ctor = bindData.getDeclaredConstructor()
            ctor.isAccessible = true
            val data = ctor.newInstance()
            field(bindData, "appInfo").set(data, ApplicationInfo().apply { packageName = SHELL_PACKAGE })
            field(activityThreadClass, "mBoundApplication").set(activityThread, data)
        }
        val system = activityThreadClass.getDeclaredMethod("getSystemContext").invoke(activityThread) as Context
        val fake = FakeContext(system)
        optional("app context") {
            val app = Instrumentation.newApplication(Application::class.java, fake)
            field(activityThreadClass, "mInitialApplication").set(activityThread, app)
        }
        fake
    }

    private fun field(c: Class<*>, name: String) = c.getDeclaredField(name).apply { isAccessible = true }

    private inline fun optional(what: String, block: () -> Unit) {
        try {
            block()
        } catch (t: Throwable) {
            log("workaround skipped ($what): $t")
        }
    }
}

class FakeContext(base: Context) : ContextWrapper(base) {
    override fun getPackageName(): String = SHELL_PACKAGE
    override fun getOpPackageName(): String = SHELL_PACKAGE
    override fun getAttributionSource(): AttributionSource =
        AttributionSource.Builder(Process.SHELL_UID).setPackageName(SHELL_PACKAGE).build()
    override fun getDeviceId(): Int = 0
    override fun getApplicationContext(): Context = this
    override fun createPackageContext(packageName: String?, flags: Int): Context = this

    @SuppressLint("SoonBlockedPrivateApi")
    override fun getSystemService(name: String): Any? {
        val service = super.getSystemService(name) ?: return null
        // These managers remember the context they were created with and send
        // its package name to the system, which must match our uid.
        if (name == Context.CLIPBOARD_SERVICE || name == Context.ACTIVITY_SERVICE) {
            try {
                service.javaClass.getDeclaredField("mContext").apply { isAccessible = true }.set(service, this)
            } catch (e: ReflectiveOperationException) {
                log("cannot patch $name: $e")
            }
        }
        return service
    }
}

fun log(s: String) {
    android.util.Log.i("AndroLinxHelper", s)
    println(s)
}
