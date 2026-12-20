package dev.androlinx

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream

class ProtoTest {
    @Test
    fun pairingCodeMatchesTheLinuxImplementation() {
        val a = ByteArray(32) { 1 }
        val b = ByteArray(32) { 2 }
        // Same vector as linux/androlinx/src/proto.rs.
        assertEquals("744382", Proto.pairingCode(a, b))
        assertEquals("744382", Proto.pairingCode(b, a))
    }

    @Test
    fun idsCompareAsUnsignedBytes() {
        assertTrue(Proto.compareUnsigned(byteArrayOf(0x7f), byteArrayOf(0x80.toByte())) < 0)
        assertEquals(0, Proto.compareUnsigned(byteArrayOf(1, 2), byteArrayOf(1, 2)))
    }

    @Test
    fun framesRoundTripAndUnknownOnesAreSkipped() {
        val out = ByteArrayOutputStream()
        val w = FrameWriter(out)
        w.json(msg("clip", "mime" to "text/plain", "text" to "héllo"))
        w.write(99, byteArrayOf(1, 2))
        val pcm = ByteArray(Proto.AUDIO_CHUNK) { 7 }
        w.write(Proto.FRAME_AUDIO, pcm)

        val r = FrameReader(ByteArrayInputStream(out.toByteArray()))
        val first = r.read() as Frame.Json
        assertEquals("clip", first.obj.getString("t"))
        assertEquals("héllo", first.obj.getString("text"))
        assertArrayEquals(pcm, (r.read() as Frame.Audio).pcm)
        assertNull(r.read())
    }

    @Test(expected = java.io.IOException::class)
    fun oversizedFrameIsAnError() {
        val n = Proto.MAX_FRAME + 1
        val head = byteArrayOf((n ushr 24).toByte(), (n ushr 16).toByte(), (n ushr 8).toByte(), n.toByte())
        FrameReader(ByteArrayInputStream(head)).read()
    }

    @Test
    fun nullValuesAreLeftOutOfMessages() {
        assertEquals("""{"t":"audio_state","on":false}""", msg("audio_state", "on" to false, "reason" to null).toString())
    }
}
