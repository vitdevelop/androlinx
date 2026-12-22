package dev.androlinx

import org.json.JSONObject
import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.security.MessageDigest

/** Wire protocol shared with the Linux daemon (docs/PROTOCOL.md). */
object Proto {
    const val PORT = 47110
    const val VERSION = 1
    const val NSD_TYPE = "_androlinx._tcp"

    const val FRAME_JSON = 1
    /** Raw PCM, signed 16-bit little endian, 16 kHz, mono. */
    const val FRAME_AUDIO = 2
    const val MAX_FRAME = 4 shl 20
    const val MAX_CLIP = 1 shl 20

    const val AUDIO_RATE = 16_000
    /** 20 ms of audio. */
    const val AUDIO_CHUNK = 640

    fun sha256(data: ByteArray): ByteArray = MessageDigest.getInstance("SHA-256").digest(data)

    fun hex(b: ByteArray): String = b.joinToString("") { "%02x".format(it) }

    /** Six digit code both users compare while pairing. Order independent. */
    fun pairingCode(a: ByteArray, b: ByteArray): String {
        val (lo, hi) = if (compareUnsigned(a, b) <= 0) a to b else b to a
        val md = MessageDigest.getInstance("SHA-256")
        md.update("androlinx-pair-v1".toByteArray())
        md.update(lo)
        md.update(hi)
        val d = md.digest()
        val n = ((d[0].toLong() and 0xff) shl 24) or ((d[1].toLong() and 0xff) shl 16) or
            ((d[2].toLong() and 0xff) shl 8) or (d[3].toLong() and 0xff)
        return "%06d".format(n % 1_000_000)
    }

    fun compareUnsigned(a: ByteArray, b: ByteArray): Int {
        for (i in 0 until minOf(a.size, b.size)) {
            val c = (a[i].toInt() and 0xff) - (b[i].toInt() and 0xff)
            if (c != 0) return c
        }
        return a.size - b.size
    }
}

/** Repeats the number of a question in its answer, if the question had one. */
fun JSONObject.withRef(ref: Long): JSONObject = apply { if (ref != 0L) put("ref", ref) }

sealed class Frame {
    class Json(val obj: JSONObject) : Frame()
    class Audio(val pcm: ByteArray) : Frame()
}

class FrameReader(input: InputStream) {
    private val din = DataInputStream(input.buffered())

    /** Returns null at end of stream. Unknown frames are skipped. */
    fun read(): Frame? {
        while (true) {
            val len = try {
                din.readInt()
            } catch (e: EOFException) {
                return null
            }
            if (len <= 0 || len > Proto.MAX_FRAME) throw IOException("bad frame length $len")
            val type = din.readUnsignedByte()
            val buf = ByteArray(len - 1)
            din.readFully(buf)
            when (type) {
                Proto.FRAME_JSON -> try {
                    return Frame.Json(JSONObject(String(buf, Charsets.UTF_8)))
                } catch (e: Exception) {
                    // malformed message: ignore
                }
                Proto.FRAME_AUDIO -> return Frame.Audio(buf)
            }
        }
    }
}

class FrameWriter(private val out: OutputStream) {
    @Synchronized
    fun write(type: Int, body: ByteArray, len: Int = body.size) {
        val n = len + 1
        val head = byteArrayOf((n ushr 24).toByte(), (n ushr 16).toByte(), (n ushr 8).toByte(), n.toByte(), type.toByte())
        val all = ByteArray(5 + len)
        System.arraycopy(head, 0, all, 0, 5)
        System.arraycopy(body, 0, all, 5, len)
        out.write(all)
        out.flush()
    }

    fun json(obj: JSONObject) = write(Proto.FRAME_JSON, obj.toString().toByteArray(Charsets.UTF_8))
}

fun msg(type: String, vararg kv: Pair<String, Any?>): JSONObject {
    val o = JSONObject().put("t", type)
    for ((k, v) in kv) if (v != null) o.put(k, v)
    return o
}
