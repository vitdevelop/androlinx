package dev.androlinx

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.util.Log

/** mDNS advertisement and browsing, so paired devices find each other on a LAN. */
class Discovery(private val e: Engine) {
    private val nsd = e.ctx.getSystemService(Context.NSD_SERVICE) as? NsdManager
    private var browser: NsdManager.DiscoveryListener? = null

    /** Looks for devices afresh: a new browse reports everything that is there now. */
    @Synchronized
    fun refresh() {
        val nsd = nsd ?: return
        browser?.let { runCatching { nsd.stopServiceDiscovery(it) } }
        browser = null
        e.main.postDelayed({ browse(nsd) }, 400)
    }

    @Synchronized
    private fun browse(nsd: NsdManager) {
        if (browser != null) return
        val l = object : NsdManager.DiscoveryListener {
            override fun onStartDiscoveryFailed(t: String?, code: Int) = Unit
            override fun onStopDiscoveryFailed(t: String?, code: Int) = Unit
            override fun onDiscoveryStarted(t: String?) = Unit
            override fun onDiscoveryStopped(t: String?) = Unit
            override fun onServiceLost(s: NsdServiceInfo?) = Unit
            override fun onServiceFound(s: NsdServiceInfo) = resolve(nsd, s)
        }
        try {
            nsd.discoverServices(Proto.NSD_TYPE, NsdManager.PROTOCOL_DNS_SD, l)
            browser = l
        } catch (ex: Exception) {
            Log.w(TAG, "discovery unavailable: $ex")
        }
    }

    fun start() {
        val nsd = nsd ?: return
        try {
            val info = NsdServiceInfo().apply {
                serviceName = e.identity.idHex.take(16)
                serviceType = Proto.NSD_TYPE
                port = Proto.PORT
                setAttribute("id", e.identity.idHex)
                setAttribute("name", e.name)
            }
            nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, object : NsdManager.RegistrationListener {
                override fun onRegistrationFailed(s: NsdServiceInfo?, code: Int) = Unit
                override fun onUnregistrationFailed(s: NsdServiceInfo?, code: Int) = Unit
                override fun onServiceRegistered(s: NsdServiceInfo?) = Unit
                override fun onServiceUnregistered(s: NsdServiceInfo?) = Unit
            })
            browse(nsd)
        } catch (ex: Exception) {
            Log.w(TAG, "discovery unavailable: $ex")
        }
    }

    @Suppress("DEPRECATION")
    private fun resolve(nsd: NsdManager, s: NsdServiceInfo) {
        try {
            nsd.resolveService(s, object : NsdManager.ResolveListener {
                override fun onResolveFailed(s: NsdServiceInfo?, code: Int) = Unit
                override fun onServiceResolved(r: NsdServiceInfo) {
                    val id = r.attributes["id"]?.let { String(it) } ?: return
                    val host = r.host?.hostAddress ?: return
                    if (id.length != 64 || host.contains(':')) return
                    val name = r.attributes["name"]?.let { String(it) } ?: "?"
                    e.onDiscovered(id, name, "$host:${r.port}")
                }
            })
        } catch (ex: Exception) {
            // one resolve at a time on older releases; the next announcement retries
        }
    }
}
