package dev.androlinx

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.net.InetSocketAddress
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.LinkedBlockingQueue
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket
import kotlin.concurrent.thread

const val TAG = "AndroLinx"

/** One TLS connection to another device. */
class PeerConn(val socket: SSLSocket, val peerRaw: ByteArray, val addr: String, val dialed: Boolean) {
    val peer: String = Proto.hex(peerRaw)
    var name = ""
    var kind = ""
    var caps: List<String> = emptyList()
    var gotHello = false
    var localAccept = false
    var remoteAccept = false
    @Volatile var ready = false
    /** When the connection was set up. */
    val since = android.os.SystemClock.elapsedRealtime()
    /** When something last arrived on it. */
    @Volatile var lastRx = since

    private val queue = LinkedBlockingQueue<Any>(512)
    private val writer = FrameWriter(socket.outputStream)

    init {
        thread(name = "peer-writer", isDaemon = true) {
            try {
                while (true) {
                    when (val item = queue.take()) {
                        is JSONObject -> writer.json(item)
                        is ByteArray -> writer.write(Proto.FRAME_AUDIO, item)
                        else -> break
                    }
                }
            } catch (e: Exception) {
                // reader notices the closed socket
            }
            runCatching { socket.close() }
        }
    }

    fun send(o: JSONObject) {
        if (!queue.offer(o)) close()
    }

    /** Audio is dropped rather than queued when the link is slow. */
    fun sendAudio(pcm: ByteArray) {
        if (queue.size < 32) queue.offer(pcm)
    }

    /** Closes after everything already queued has been written. */
    fun closeGracefully() {
        if (!queue.offer(CLOSE)) close()
    }

    fun close() {
        queue.clear()
        queue.offer(CLOSE)
        runCatching { socket.close() }
    }

    private companion object {
        val CLOSE = Any()
    }
}

/**
 * Owns the network side: identity, paired devices, connections and message
 * routing to [ClipSync], [CallProvider], [CallClient] and [HelperLink].
 * All mutable state is guarded by the engine's monitor.
 */
class Engine(val ctx: Context) {
    val identity = Identity()
    val prefs = ctx.getSharedPreferences("androlinx", Context.MODE_PRIVATE)!!
    val main = Handler(Looper.getMainLooper())

    private val conns = HashMap<String, PeerConn>()
    private val trusted = HashMap<String, JSONObject>()
    private val addresses = LinkedHashSet<String>()
    /** Addresses of paired devices found by discovery; not persisted. */
    private val autoAddrs = HashSet<String>()
    private val dialing = HashSet<String>()
    private val addrPeer = HashMap<String, String>()
    private val discovered = LinkedHashMap<String, Pair<String, String>>()
    private val listeners = CopyOnWriteArrayList<() -> Unit>()
    private var started = false

    var name: String = prefs.getString("name", null) ?: Build.MODEL ?: "Android"
        private set

    val clip = ClipSync(this)
    val helper = HelperLink(this)
    val provider = CallProvider(this)
    val client = CallClient(this)
    val adb = AdbStarter(this)
    val messages = Messages(this)
    private val discovery = Discovery(this)

    init {
        runCatching {
            val t = JSONObject(prefs.getString("trusted", "{}")!!)
            for (k in t.keys()) trusted[k] = t.getJSONObject(k)
        }
        // Only addresses of devices that are still paired: an address left over
        // from a forgotten device, or from before one moved, would be tried forever.
        val known = trusted.values.map { it.optString("addr") }.toSet()
        addresses.addAll(prefs.getStringSet("addresses", emptySet())!!.filter { it in known })
    }

    @Synchronized
    fun start() {
        if (started) return
        started = true
        watchNetwork()
        thread(name = "server", isDaemon = true) { serve() }
        thread(name = "ping", isDaemon = true) {
            var tick = 0
            while (true) {
                Thread.sleep(2000)
                tick++
                val all = synchronized(this) { conns.values.toList() }
                val ping = msg("ping")
                // The devices carrying call audio are pinged more often, so a
                // dead connection shows within seconds: during a call, a few
                // seconds without anything means the other side moved to
                // another Wi-Fi access point. Closing the connection lets the
                // new one take over the call audio (see CallProvider.onPeerGone).
                val audio = setOfNotNull(
                    provider.audioPeer?.takeIf { provider.audioOn },
                    client.audioPeer?.takeIf { client.audioOn },
                )
                val now = android.os.SystemClock.elapsedRealtime()
                all.forEach { c ->
                    val inCall = c.peer in audio
                    if (tick % 4 == 0 || inCall) c.send(ping)
                    if (inCall && c.ready && now - c.lastRx > 6_000) {
                        Log.w(TAG, "nothing from ${c.peer.take(8)} for 6 s during the call; closing the connection")
                        c.close()
                    }
                }
            }
        }
        for (a in addresses) ensureDial(a)
        for (t in trusted.values) t.optString("addr").takeIf { it.isNotEmpty() }?.let {
            autoAddrs.add(it)
            ensureDial(it)
        }
        clip.start()
        provider.start()
        discovery.start()
    }

    // ---- listeners -------------------------------------------------------

    fun addListener(l: () -> Unit) = listeners.add(l)
    fun removeListener(l: () -> Unit) = listeners.remove(l)

    private val notify = Runnable { listeners.forEach { it() } }

    /** Tells the UI something changed (coalesced, on the main thread). */
    fun changed() {
        main.removeCallbacks(notify)
        main.post(notify)
    }

    // ---- persistence -----------------------------------------------------

    private fun save() {
        val t = JSONObject()
        for ((k, v) in trusted) t.put(k, v)
        prefs.edit().putString("trusted", t.toString()).putStringSet("addresses", HashSet(addresses)).apply()
    }

    @Synchronized
    fun rename(n: String) {
        name = n.take(64)
        prefs.edit().putString("name", name).apply()
        conns.values.forEach { sendHello(it) }
        changed()
    }

    // ---- connections -----------------------------------------------------

    private fun serve() {
        while (true) {
            try {
                val ss = identity.sslContext.serverSocketFactory.createServerSocket() as SSLServerSocket
                ss.reuseAddress = true
                ss.needClientAuth = true
                ss.bind(InetSocketAddress(Proto.PORT))
                Log.i(TAG, "listening on port ${Proto.PORT}")
                while (true) {
                    val s = ss.accept() as SSLSocket
                    thread(name = "peer-in", isDaemon = true) {
                        try {
                            s.soTimeout = 10_000
                            s.startHandshake()
                            runConn(s, false, s.inetAddress.hostAddress + ":" + s.port)
                        } catch (e: Exception) {
                            Log.d(TAG, "inbound connection failed: $e")
                            runCatching { s.close() }
                        }
                    }
                }
            } catch (e: Exception) {
                Log.w(TAG, "server socket: $e")
                Thread.sleep(5000)
            }
        }
    }

    @Synchronized
    private fun ensureDial(addr: String) {
        if (!dialing.add(addr)) return
        thread(name = "dial-$addr", isDaemon = true) {
            var fails = 0
            while (true) {
                val go = synchronized(this) {
                    if (addr !in addresses && addr !in autoAddrs) {
                        dialing.remove(addr)
                        return@thread
                    }
                    // The device at this address, also when it is only known from an earlier run.
                    val peer = addrPeer[addr] ?: trusted.entries.firstOrNull { it.value.optString("addr") == addr }?.key
                    peer?.let { conns.containsKey(it) } != true
                }
                var failed = false
                if (go) {
                    try {
                        val i = addr.lastIndexOf(':')
                        val s = identity.sslContext.socketFactory.createSocket() as SSLSocket
                        s.connect(InetSocketAddress(addr.substring(0, i), addr.substring(i + 1).toInt()), 8000)
                        s.soTimeout = 10_000
                        s.startHandshake()
                        runConn(s, true, addr)
                    } catch (e: Exception) {
                        Log.d(TAG, "dial $addr: $e")
                        failed = true
                    }
                }
                // Waits between attempts, longer while the address does not answer
                // (4 s, 8 s, … up to a minute); [refresh] cuts the wait short.
                fails = if (failed) minOf(fails + 1, 4) else 0
                synchronized(retry) { retry.wait(minOf(4000L shl fails, 60_000L)) }
            }
        }
    }

    /** Runs the read loop of an established connection; returns when it ends. */
    private fun runConn(s: SSLSocket, dialed: Boolean, addr: String) {
        val cert = s.session.peerCertificates.firstOrNull() ?: throw java.io.IOException("no peer certificate")
        s.tcpNoDelay = true
        // Peers ping every few seconds; silence this long means the link is dead.
        s.soTimeout = 30_000
        val conn = PeerConn(s, Proto.sha256(cert.encoded), addr, dialed)
        if (!register(conn)) {
            conn.close()
            return
        }
        try {
            val reader = FrameReader(s.inputStream)
            while (true) {
                val f = reader.read() ?: break
                conn.lastRx = android.os.SystemClock.elapsedRealtime()
                when (f) {
                    is Frame.Json -> onMessage(conn, f.obj)
                    is Frame.Audio -> onAudio(conn, f.pcm)
                }
            }
        } catch (e: Exception) {
            Log.d(TAG, "connection to ${conn.peer.take(8)}: $e")
        } finally {
            conn.close()
            unregister(conn)
        }
    }

    @Synchronized
    private fun register(conn: PeerConn): Boolean {
        if (conn.peer == identity.idHex) return false
        if (conn.dialed) addrPeer[conn.addr] = conn.peer
        // Two devices may dial each other at once. Keep the connection dialed
        // by the device with the smaller id, unless the old one is not that.
        // That race only happens between connections a few seconds apart: a
        // device connecting again later has lost the old connection (one of
        // them moved to another Wi-Fi access point), so the new one wins.
        val preferredDialerIsMe = identity.idHex < conn.peer
        conns[conn.peer]?.let { old ->
            val young = android.os.SystemClock.elapsedRealtime() - old.since < 10_000
            val oldPreferred = old.dialed == preferredDialerIsMe && young
            val newPreferred = conn.dialed == preferredDialerIsMe
            if (oldPreferred && !newPreferred) return false
            old.close()
        }
        val isTrusted = trusted.containsKey(conn.peer)
        if (!isTrusted && conns.values.count { !it.ready } >= 4) return false
        conn.localAccept = isTrusted
        conns[conn.peer] = conn
        Log.i(TAG, "connected: ${conn.peer.take(8)} at ${conn.addr}")
        sendHello(conn)
        changed()
        return true
    }

    private fun unregister(conn: PeerConn) {
        synchronized(this) {
            if (conns[conn.peer] !== conn) return
            conns.remove(conn.peer)
        }
        Log.i(TAG, "disconnected: ${conn.peer.take(8)}")
        provider.onPeerGone(conn.peer)
        client.onPeerGone(conn)
        changed()
    }

    private fun caps(): JSONArray {
        val a = JSONArray(listOf("clipboard", "telephony_client", "audio", "sms_client", "ref"))
        if (provider.enabled) a.put("telephony")
        if (SmsData.enabled(this)) a.put("sms")
        return a
    }

    private fun sendHello(conn: PeerConn) {
        conn.send(
            msg(
                "hello", "v" to Proto.VERSION, "name" to name, "kind" to "android",
                "caps" to caps(), "trusted" to trusted.containsKey(conn.peer),
            )
        )
    }

    @Synchronized
    fun capsChanged() {
        conns.values.forEach { sendHello(it) }
    }

    /** Must be called with the monitor held. */
    private fun checkReady(conn: PeerConn): Boolean {
        if (conn.ready || !conn.gotHello || !conn.localAccept || !conn.remoteAccept) return false
        conn.ready = true
        val entry = trusted.getOrPut(conn.peer) { JSONObject() }
        entry.put("name", conn.name).put("kind", conn.kind)
        if (conn.dialed) entry.put("addr", conn.addr) else learnAddress(conn, entry)
        save()
        Log.i(TAG, "paired and ready: ${conn.name} (${conn.peer.take(8)})")
        return true
    }

    /**
     * A known device connected to us from another address than the one we
     * remember (phones get a new one when they rejoin Wi-Fi): remember where
     * it is now and stop trying the old address. Must be called with the
     * monitor held.
     */
    private fun learnAddress(conn: PeerConn, entry: JSONObject) {
        val host = conn.addr.substringBeforeLast(':')
        if (host.isEmpty() || ':' in host) return // IPv4 only
        val old = entry.optString("addr")
        if (old.isNotEmpty() && !old.endsWith(":${Proto.PORT}")) return
        val now = "$host:${Proto.PORT}"
        if (old == now) return
        if (old.isNotEmpty()) {
            autoAddrs.remove(old)
            addresses.remove(old)
            addrPeer.remove(old)
        }
        entry.put("addr", now)
        addresses.add(now)
        addrPeer[now] = conn.peer
        ensureDial(now)
        Log.i(TAG, "${conn.name} is now at another address")
    }

    private fun onMessage(conn: PeerConn, m: JSONObject) {
        when (m.optString("t")) {
            "ping" -> return conn.send(msg("pong"))
            "pong" -> return
            "hello" -> {
                val becameReady = synchronized(this) {
                    conn.name = m.optString("name").take(64)
                    conn.kind = m.optString("kind")
                    conn.caps = m.optJSONArray("caps")?.let { a -> (0 until a.length()).map { a.optString(it) } } ?: emptyList()
                    conn.gotHello = true
                    conn.remoteAccept = m.optBoolean("trusted")
                    if (conn.localAccept && !conn.remoteAccept) conn.send(msg("pair", "accept" to true))
                    checkReady(conn)
                }
                if (becameReady) onReady(conn)
                changed()
                return
            }
            "pair" -> {
                if (m.optBoolean("accept")) {
                    val becameReady = synchronized(this) {
                        conn.remoteAccept = true
                        checkReady(conn)
                    }
                    if (becameReady) onReady(conn)
                } else {
                    Log.i(TAG, "${conn.peer.take(8)} declined pairing")
                    leaving(conn.peer, "the device was unpaired")
                    unpair(conn)
                    conn.close()
                }
                changed()
                return
            }
        }
        if (!conn.ready) return
        when (m.optString("t")) {
            "clip" -> if (m.optString("mime") == "text/plain") clip.onRemote(m.optString("text"), conn.name)
            "calls" -> client.onCalls(conn.peer, conn.name, m.optJSONArray("calls") ?: JSONArray(), m.optString("audio", "none"), m.optBoolean("control"))
            "data" -> client.onData(m.optString("what"), m.optString("arg"), conn.peer, m.optLong("ref"), m.optJSONArray("list")?.takeIf { !m.has("error") }, m.optString("error").ifEmpty { null })
            "query" -> when (val what = m.optString("what")) {
                "sms_threads", "sms_thread" -> SmsData.answer(this, conn, what, m.optString("arg"), m.optLong("ref"))
                else -> PhoneData.answer(this, conn, what, m.optLong("ref"))
            }
            "sms_send" -> SmsData.send(this, conn, m.optString("to"), m.optString("text"), m.optLong("ref"))
            "sms" -> messages.onIncoming(conn, m)
            "call" -> provider.onAction(m.optString("action"), m.optString("number"), m.optString("id").ifEmpty { null }, m.optString("key").ifEmpty { null })
            "audio" -> provider.onAudioRequest(conn.peer, m.optBoolean("on"), m.optBoolean("resume"))
            "audio_state" -> client.onAudioState(conn.peer, m.optBoolean("on"), m.optString("reason").ifEmpty { null }, m.optString("mode") == "listen")
        }
    }

    private fun onReady(conn: PeerConn) {
        provider.sendCallsTo(conn)
        provider.onPeerReady(conn)
        client.onPeerReady(conn)
        clip.onPeerReady(conn)
    }

    private fun onAudio(conn: PeerConn, pcm: ByteArray) {
        if (!conn.ready) return
        when (conn.peer) {
            provider.audioPeer -> helper.sendUplink(pcm)
            client.audioPeer -> client.play(pcm)
        }
    }

    // ---- sending ---------------------------------------------------------

    @Synchronized
    fun conn(peer: String): PeerConn? = conns[peer]?.takeIf { it.ready }

    fun send(peer: String, m: JSONObject): Boolean {
        val c = conn(peer) ?: return false
        c.send(m)
        return true
    }

    fun broadcast(m: JSONObject, cap: String? = null) {
        val all = synchronized(this) { conns.values.filter { it.ready && (cap == null || cap in it.caps) } }
        all.forEach { it.send(m) }
    }

    // ---- actions from the UI or adb --------------------------------------

    private val retry = Object()

    /**
     * When this device's address changes (it moved to another Wi-Fi access
     * point, such as from a repeater to the router), connections are tried
     * again at once instead of after the next wait: a call carried by another
     * device then continues within seconds.
     */
    private fun watchNetwork() {
        runCatching {
            val cm = ctx.getSystemService(android.net.ConnectivityManager::class.java)
            cm.registerDefaultNetworkCallback(object : android.net.ConnectivityManager.NetworkCallback() {
                private var last: String? = null

                override fun onLinkPropertiesChanged(network: android.net.Network, lp: android.net.LinkProperties) {
                    val now = lp.linkAddresses.mapNotNull { it.address.hostAddress }.sorted().joinToString()
                    val before = last
                    last = now
                    if (before != null && before != now) {
                        Log.i(TAG, "network address changed: connecting again")
                        main.post { reconnectNow() }
                    }
                }

                override fun onLost(network: android.net.Network) {
                    last = null
                }
            })
        }.onFailure { Log.w(TAG, "cannot watch the network: $it") }
    }

    /**
     * The user asked for the current state: try the offline devices now
     * instead of at the next attempt, look for devices on the network again
     * (dropping ones that are gone), and re-check the SIM and the helper.
     */
    fun refresh() {
        reconnectNow()
        provider.refreshRole()
        adb.auto()
        changed()
    }

    /** Tries the offline devices now and looks for devices on the network again. */
    private fun reconnectNow() {
        synchronized(this) { discovered.clear() }
        synchronized(retry) { retry.notifyAll() }
        discovery.refresh()
    }

    fun connect(address: String) {
        val addr = if (address.contains(':')) address.trim() else "${address.trim()}:${Proto.PORT}"
        synchronized(this) {
            addresses.add(addr)
            save()
        }
        ensureDial(addr)
        changed()
    }

    /** Resolves a full id, an id prefix or a device name. */
    @Synchronized
    fun findPeer(key: String): String? {
        val hits = (conns.values.filter { it.peer.startsWith(key) || it.name == key }.map { it.peer } +
            trusted.filter { it.key.startsWith(key) || it.value.optString("name") == key }.keys).distinct()
        return hits.singleOrNull()
    }

    fun pair(peer: String, accept: Boolean) {
        val conn = synchronized(this) { conns[peer] } ?: return
        if (accept) {
            val becameReady = synchronized(this) {
                if (!conn.localAccept) {
                    conn.localAccept = true
                    conn.send(msg("pair", "accept" to true))
                }
                checkReady(conn)
            }
            if (becameReady) onReady(conn)
        } else {
            leaving(conn.peer, "the device was unpaired")
            conn.send(msg("pair", "accept" to false))
            unpair(conn)
            conn.closeGracefully()
        }
        changed()
    }

    /**
     * A device is about to be disconnected on purpose: call audio it carries
     * (or that this device carries for it) is handed back at once, without
     * the wait meant for a connection lost on the way.
     */
    private fun leaving(peer: String, why: String) {
        provider.releaseFor(peer, why)
        client.releaseFor(peer)
    }

    /** This app is exiting: hand back all call audio before the connections close. */
    fun goodbye() {
        provider.audioPeer?.let { provider.releaseFor(it, "AndroLinx was closed on the phone") }
        client.audioPeer?.let { client.releaseFor(it) }
    }

    /**
     * Drops the trust in a device and stops dialing its address; otherwise a
     * declined request would pop up again every few seconds.
     */
    @Synchronized
    private fun unpair(conn: PeerConn) {
        trusted.remove(conn.peer)
        if (conn.dialed) {
            addresses.remove(conn.addr)
            autoAddrs.remove(conn.addr)
        }
        save()
    }

    fun forget(peer: String) {
        val conn = synchronized(this) {
            val t = trusted.remove(peer)
            t?.optString("addr")?.let {
                addresses.remove(it)
                autoAddrs.remove(it)
            }
            save()
            conns[peer]
        }
        leaving(peer, "the device was unpaired")
        conn?.send(msg("pair", "accept" to false))
        conn?.closeGracefully()
        changed()
    }

    /** For tests over adb: ignore what is found on the network, for a predictable device list. */
    var discoveryIgnored: Boolean
        get() = prefs.getBoolean("discovery_ignored", false)
        set(v) {
            prefs.edit().putBoolean("discovery_ignored", v).apply()
        }

    @Synchronized
    fun onDiscovered(id: String, devName: String, addr: String) {
        if (id == identity.idHex || discoveryIgnored) return
        discovered[id] = devName to addr
        trusted[id]?.let {
            val old = it.optString("addr")
            if (old != addr) {
                // The device moved to another address: stop trying the old one.
                if (old.isNotEmpty()) {
                    autoAddrs.remove(old)
                    if (addrPeer[old] == id) addresses.remove(old)
                }
                it.put("addr", addr)
                save()
            }
            autoAddrs.add(addr)
            ensureDial(addr)
        }
        changed()
    }

    // ---- state for the UI ------------------------------------------------

    class PeerInfo(val id: String, val name: String, val kind: String, val connected: Boolean, val addr: String)
    class PairInfo(val id: String, val name: String, val code: String, val accepted: Boolean)

    @Synchronized
    fun peers(): List<PeerInfo> {
        val out = conns.values.filter { it.ready }.map { PeerInfo(it.peer, it.name, it.kind, true, it.addr) }.toMutableList()
        for ((id, t) in trusted) if (conns[id]?.ready != true) {
            out.add(PeerInfo(id, t.optString("name"), t.optString("kind"), false, t.optString("addr")))
        }
        return out
    }

    @Synchronized
    fun pairing(): List<PairInfo> = conns.values.filter { !it.ready && it.gotHello }
        .map { PairInfo(it.peer, it.name, Proto.pairingCode(identity.id, it.peerRaw), it.localAccept) }

    @Synchronized
    fun nearby(): List<PeerInfo> = discovered.filter { it.key !in trusted }
        .map { PeerInfo(it.key, it.value.first, "", false, it.value.second) }

    fun hasPermission(p: String) = ctx.checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED

    fun statusJson(): JSONObject {
        val o = JSONObject().put("id", identity.idHex).put("name", name)
        o.put("peers", JSONArray(peers().map { JSONObject().put("id", it.id).put("name", it.name).put("connected", it.connected).put("addr", it.addr) }))
        o.put("pairing", JSONArray(pairing().map { JSONObject().put("id", it.id).put("name", it.name).put("code", it.code).put("accepted", it.accepted) }))
        o.put("helper", JSONObject().put("connected", helper.connected).put("audio", helper.audioCap).put("info", helper.info))
        o.put("adb", JSONObject().put("paired", adb.paired).put("pairing", adb.pairing).put("working", adb.working).put("status", adb.status ?: JSONObject.NULL))
        o.put("provider", provider.statusJson())
        o.put("client", client.statusJson())
        o.put("clips", clip.entries().size)
        o.put("sms", JSONObject().put("shared", SmsData.enabled(this)).put("phone", messages.phone() != null).put("received", messages.received))
        return o
    }
}
