package dev.androlinx.helper

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.IBinder
import android.os.Looper
import android.os.Process
import org.json.JSONObject
import java.io.DataInputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.security.MessageDigest
import java.security.SecureRandom
import kotlin.concurrent.thread
import kotlin.system.exitProcess

/**
 * Helper process for the things Android only lets the shell user do: read the
 * clipboard in the background and tap the audio of a phone call.
 *
 * Started from a computer after each boot:
 *
 *     adb shell 'CLASSPATH=$(pm path dev.androlinx | cut -d: -f2) setsid app_process / dev.androlinx.helper.Main >/dev/null 2>&1 &'
 *
 * It listens on a loopback port and tells the app where by starting the app's
 * service, which only shell may do, passing a random token the app must send
 * back. Nothing else can learn the token, so only the app can use the helper.
 */
object Main {
    private const val APP = "dev.androlinx"
    private const val T_CLIP = 1
    private const val T_AUDIO_DOWN = 2
    private const val T_AUDIO_UP = 3
    private const val T_CMD = 4
    private const val T_EVENT = 5

    private val token = ByteArray(24).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
    @Volatile private var out: OutputStream? = null
    private lateinit var audio: CallAudio
    private var systemBinder: IBinder? = null

    @JvmStatic
    fun main(args: Array<String>) {
        if (Process.myUid() != Process.SHELL_UID) {
            System.err.println("androlinx helper must be started from adb shell (uid ${Process.myUid()})")
            exitProcess(1)
        }
        awaitSystem()
        @Suppress("DEPRECATION")
        Looper.prepareMainLooper()
        val ctx = Environment.context
        audio = CallAudio(ctx) { pcm -> send(T_AUDIO_DOWN, pcm) }
        log("androlinx helper started, call audio: ${audio.capability()}")
        thread(name = "grants", isDaemon = true) { grant() }

        watchClipboard(ctx)
        thread(name = "link") { serve() }
        Looper.loop()
    }

    /**
     * Things only the shell may switch on for the app, once: per-call control
     * (hold, merge) and turning Wireless debugging on, which is how the app
     * restarts this helper by itself after a reboot.
     */
    private fun grant() {
        for (cmd in listOf(
            listOf("cmd", "appops", "set", APP, "MANAGE_ONGOING_CALLS", "allow"),
            listOf("pm", "grant", APP, "android.permission.WRITE_SECURE_SETTINGS"),
        )) {
            try {
                val p = ProcessBuilder(cmd).redirectErrorStream(true).start()
                val out = p.inputStream.bufferedReader().readText().trim()
                if (p.waitFor() != 0 || out.isNotEmpty()) log("${cmd.take(3).joinToString(" ")}: $out")
            } catch (t: Throwable) {
                log("${cmd.take(3).joinToString(" ")} failed: $t")
            }
        }
    }

    private fun service(name: String): IBinder? = try {
        Class.forName("android.os.ServiceManager").getMethod("getService", String::class.java).invoke(null, name) as IBinder?
    } catch (t: Throwable) {
        null
    }

    /**
     * Waits for the system services, then arranges a restart of this process
     * should they die: every manager object would keep pointing at the old,
     * dead system server.
     */
    private fun awaitSystem() {
        var tries = 0
        while (listOf("activity", "clipboard", "audio", "package").any { service(it) == null }) {
            if (++tries > 120) exitProcess(1)
            Thread.sleep(1000)
        }
        // Kept in a field: a collected proxy would silently drop the death link.
        val am = service("activity") ?: exitProcess(1)
        systemBinder = am
        val onDeath = {
            log("system restarted, restarting helper")
            restart(System.getenv("CLASSPATH") ?: "")
        }
        runCatching { am.linkToDeath({ onDeath() }, 0) }
        thread(name = "system-watch", isDaemon = true) {
            while (true) {
                Thread.sleep(5000)
                if (!am.pingBinder()) onDeath()
            }
        }
    }

    private fun restart(classpath: String): Nothing {
        runCatching {
            ProcessBuilder("sh", "-c", "CLASSPATH=$classpath setsid app_process / dev.androlinx.helper.Main >/dev/null 2>&1 &").start().waitFor()
        }
        exitProcess(0)
    }

    private fun watchClipboard(ctx: FakeContext) {
        val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return log("no clipboard service")
        cm.addPrimaryClipChangedListener {
            try {
                val clip = cm.primaryClip ?: return@addPrimaryClipChangedListener
                if (clip.description?.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true) return@addPrimaryClipChangedListener
                if (clip.itemCount == 0) return@addPrimaryClipChangedListener
                val text = clip.getItemAt(0).text?.toString() ?: return@addPrimaryClipChangedListener
                if (text.isNotEmpty()) send(T_CLIP, text.toByteArray())
            } catch (t: Throwable) {
                log("clipboard read failed: $t")
            }
        }
    }

    private fun appPath(): String? = try {
        val p = ProcessBuilder("pm", "path", APP).redirectErrorStream(true).start()
        val line = p.inputStream.bufferedReader().readLines().firstOrNull { it.startsWith("package:") }
        p.waitFor()
        line?.removePrefix("package:")?.trim()
    } catch (t: Throwable) {
        null
    }

    /** The app's process id at the time it asked the helper to wait; null while not waiting. */
    @Volatile private var parked: String? = null

    private fun appPid(): String? = try {
        val p = ProcessBuilder("pidof", APP).redirectErrorStream(true).start()
        val out = p.inputStream.bufferedReader().readText().trim()
        p.waitFor()
        out.ifEmpty { null }
    } catch (t: Throwable) {
        null
    }

    private fun announce(port: Int) {
        try {
            ProcessBuilder(
                "am", "start-foreground-service", "-n", "$APP/.SyncService",
                "--ei", "helper_port", port.toString(), "--es", "helper_token", token,
            ).redirectErrorStream(true).start().apply {
                inputStream.readBytes()
                waitFor()
            }
        } catch (t: Throwable) {
            log("announce failed: $t")
        }
    }

    private fun serve() {
        val server = ServerSocket(0, 1, InetAddress.getLoopbackAddress())
        server.soTimeout = 15_000
        var missing = 0
        var wait = 5_000L
        while (true) {
            val path = appPath()
            if (path == null) {
                // The app was removed: nothing left to serve.
                if (++missing >= 3) {
                    log("app is not installed, exiting")
                    exitProcess(0)
                }
            } else {
                missing = 0
                val mine = System.getenv("CLASSPATH")
                if (!mine.isNullOrEmpty() && mine != path) {
                    // The app was updated: continue with the new code.
                    log("app updated, restarting helper")
                    restart(path)
                }
                // Exited by the user: the app comes back in a new process, or
                // connects here itself if its old process is still around.
                val was = parked
                if (was != null) {
                    val now = appPid()
                    if (now != null && now != was) parked = null
                }
                if (parked == null) announce(server.localPort)
            }
            val s = try {
                if (parked != null) server.soTimeout = 3_000 else server.soTimeout = 15_000
                server.accept()
            } catch (e: SocketTimeoutException) {
                if (parked != null) continue
                Thread.sleep(wait)
                wait = minOf(wait * 2, 60_000L)
                continue
            }
            wait = 5_000L
            try {
                handle(s)
            } catch (t: Throwable) {
                log("link closed: $t")
            } finally {
                out = null
                audio.stop()
                runCatching { s.close() }
            }
            Thread.sleep(1000)
        }
    }

    private fun handle(s: Socket) {
        s.tcpNoDelay = true
        s.soTimeout = 5000
        val input = s.getInputStream()
        val line = StringBuilder()
        while (line.length <= token.length) {
            val b = input.read()
            if (b < 0 || b == '\n'.code) break
            line.append(b.toChar())
        }
        if (!MessageDigest.isEqual(line.toString().toByteArray(), token.toByteArray())) {
            log("rejected a connection with a wrong token")
            return
        }
        s.soTimeout = 0
        parked = null
        out = s.getOutputStream()
        event(JSONObject().put("ev", "hello").put("audio", audio.capability()).put("info", "android ${android.os.Build.VERSION.RELEASE}"))
        log("app connected")

        val din = DataInputStream(input.buffered())
        while (true) {
            val type = din.readUnsignedByte()
            val len = din.readInt()
            if (len < 0 || len > (1 shl 20)) return
            val buf = ByteArray(len)
            din.readFully(buf)
            when (type) {
                T_AUDIO_UP -> audio.uplink(buf)
                T_CMD -> when (JSONObject(String(buf)).optString("cmd")) {
                    "audio_start" -> try {
                        val mode = audio.start()
                        event(JSONObject().put("ev", "audio").put("on", true).put("mode", mode))
                    } catch (t: Throwable) {
                        event(JSONObject().put("ev", "audio").put("on", false).put("error", t.message ?: t.toString()))
                    }
                    "audio_stop" -> audio.stop()
                    // The calls on the phone changed while one is carried elsewhere.
                    "audio_redirect" -> audio.redirectSoon()
                    // The user exited the app: stop starting it, until it
                    // runs again by itself.
                    "park" -> {
                        parked = appPid() ?: ""
                        log("app exited, waiting for it to be opened")
                        return
                    }
                }
            }
        }
    }

    private fun event(o: JSONObject) = send(T_EVENT, o.toString().toByteArray())

    private fun send(type: Int, body: ByteArray) {
        synchronized(this) {
            val o = out ?: return
            try {
                val n = body.size
                o.write(byteArrayOf(type.toByte(), (n ushr 24).toByte(), (n ushr 16).toByte(), (n ushr 8).toByte(), n.toByte()))
                o.write(body)
                o.flush()
            } catch (e: Exception) {
                out = null
            }
        }
    }
}
