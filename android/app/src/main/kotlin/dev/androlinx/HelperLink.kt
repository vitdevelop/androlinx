package dev.androlinx

import android.util.Log
import org.json.JSONObject
import java.io.DataInputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.Socket
import kotlin.concurrent.thread

/**
 * Link to the shell helper (`dev.androlinx.helper.Main`, started over adb).
 * The helper runs as the shell user, which may read the clipboard in the
 * background and intercept call audio; this app may not.
 *
 * The helper listens on a loopback port and announces `port` and a random
 * `token` by starting [SyncService], which only shell and system can do.
 */
class HelperLink(private val e: Engine) {
    @Volatile var connected = false
        private set
    /** `full`, `listen` or `none`. */
    @Volatile var audioCap = "none"
        private set
    @Volatile var info = ""
        private set

    private var out: OutputStream? = null
    private var socket: Socket? = null

    /** Where the helper last announced itself, to reach it after [park]. */
    @Volatile private var last: Pair<Int, String>? = null

    /** Tells the helper to stop announcing itself until the app runs again, and lets go of it. */
    fun park(port: Int = 0, token: String? = null) {
        if (port > 0 && token != null) {
            last = port to token
            thread(name = "helper-park", isDaemon = true) {
                runCatching {
                    Socket(InetAddress.getLoopbackAddress(), port).use { s ->
                        val o = s.getOutputStream()
                        o.write((token + "\n").toByteArray())
                        val body = "{\"cmd\":\"park\"}".toByteArray()
                        o.write(byteArrayOf(T_CMD.toByte(), 0, 0, 0, body.size.toByte()))
                        o.write(body)
                        o.flush()
                        Thread.sleep(200)
                    }
                }
            }
        } else {
            command("park")
        }
    }

    /** After [park] in a process that is still alive: connect to the helper again. */
    fun wake() {
        last?.let { (port, token) -> attach(port, token) }
    }

    fun attach(port: Int, token: String) {
        last = port to token
        thread(name = "helper-link", isDaemon = true) {
            var s: Socket? = null
            try {
                s = Socket(InetAddress.getLoopbackAddress(), port)
                s.tcpNoDelay = true
                val o = s.getOutputStream()
                o.write((token + "\n").toByteArray())
                o.flush()
                synchronized(this) {
                    runCatching { socket?.close() }
                    socket = s
                    out = o
                }
                val din = DataInputStream(s.getInputStream().buffered())
                while (true) {
                    val type = din.readUnsignedByte()
                    val len = din.readInt()
                    if (len < 0 || len > Proto.MAX_FRAME) break
                    val buf = ByteArray(len)
                    din.readFully(buf)
                    when (type) {
                        T_CLIP -> e.clip.onLocal(String(buf, Charsets.UTF_8))
                        T_AUDIO_DOWN -> e.provider.onDownlink(buf)
                        T_EVENT -> onEvent(JSONObject(String(buf, Charsets.UTF_8)))
                    }
                }
            } catch (ex: Exception) {
                Log.d(TAG, "helper link: $ex")
            } finally {
                runCatching { s?.close() }
                val wasCurrent = synchronized(this) {
                    if (socket === s) {
                        socket = null
                        out = null
                        true
                    } else false
                }
                if (wasCurrent && connected) {
                    connected = false
                    // Without a computer around, the app can start it again itself.
                    if (!App.exited(e.ctx)) e.main.postDelayed({ e.adb.auto() }, 15_000)
                    audioCap = "none"
                    Log.i(TAG, "helper disconnected")
                    e.provider.onHelperChanged()
                    e.changed()
                }
            }
        }
    }

    private fun onEvent(ev: JSONObject) {
        when (ev.optString("ev")) {
            "hello" -> {
                audioCap = ev.optString("audio", "none")
                info = ev.optString("info")
                connected = true
                Log.i(TAG, "helper connected: audio=$audioCap $info")
                e.provider.onHelperChanged()
                e.changed()
            }
            "audio" -> e.provider.onHelperAudio(ev.optBoolean("on"), ev.optString("error").ifEmpty { null }, ev.optString("mode", "full"))
        }
    }

    /**
     * Writes happen on a dedicated thread: callers include the main thread,
     * which may not touch sockets.
     */
    private val writes = java.util.concurrent.LinkedBlockingQueue<Pair<Int, ByteArray>>(256)

    init {
        thread(name = "helper-writer", isDaemon = true) {
            while (true) {
                val (type, body) = writes.take()
                synchronized(this) {
                    val o = out ?: return@synchronized
                    try {
                        val n = body.size
                        o.write(byteArrayOf(type.toByte(), (n ushr 24).toByte(), (n ushr 16).toByte(), (n ushr 8).toByte(), n.toByte()))
                        o.write(body)
                        o.flush()
                    } catch (ex: Exception) {
                        Log.d(TAG, "helper write: $ex")
                        runCatching { socket?.close() }
                    }
                }
            }
        }
    }

    private fun write(type: Int, body: ByteArray) {
        // Commands must not be lost; audio may be.
        if (type == T_AUDIO_UP) {
            if (writes.size < 32) writes.offer(type to body)
        } else {
            writes.offer(type to body)
        }
    }

    fun command(cmd: String) = write(T_CMD, JSONObject().put("cmd", cmd).toString().toByteArray())

    fun sendUplink(pcm: ByteArray) = write(T_AUDIO_UP, pcm)

    companion object {
        const val T_CLIP = 1
        const val T_AUDIO_DOWN = 2
        const val T_AUDIO_UP = 3
        const val T_CMD = 4
        const val T_EVENT = 5
    }
}
