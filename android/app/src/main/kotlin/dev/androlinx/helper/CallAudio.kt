package dev.androlinx.helper

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

const val RATE = 16_000
const val CHUNK = 640

/**
 * Taps the audio of the cellular call in progress.
 *
 * Preferred path: the platform's call audio interception API
 * (AudioManager.getCallDownlinkExtractionAudioRecord and
 * getCallUplinkInjectionAudioTrack). It needs CALL_AUDIO_INTERCEPTION, which
 * the shell user holds, and a device whose audio HAL exposes the telephony
 * streams (AudioManager.isPstnCallAudioInterceptable).
 *
 * Fallback: record the VOICE_DOWNLINK source, which gives listen-only audio.
 */
@SuppressLint("MissingPermission", "PrivateApi", "DiscouragedPrivateApi", "SoonBlockedPrivateApi", "WrongConstant")
class CallAudio(private val ctx: FakeContext, private val onDownlink: (ByteArray) -> Unit) {
    private val am: AudioManager = try {
        // Built by hand so that it carries the shell identity (see FakeContext).
        AudioManager::class.java.getDeclaredConstructor(Context::class.java).apply { isAccessible = true }.newInstance(ctx)
    } catch (t: Throwable) {
        ctx.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    }

    private var record: AudioRecord? = null
    private var track: AudioTrack? = null
    @Volatile private var running = false
    private var redirected = false
    private var savedVolume = -1

    /**
     * Audio for the call that has arrived from the network but is not played
     * yet, at most 400 ms. Wi-Fi delivers it in bursts, above all while the
     * phone's screen is off; writing each burst straight to the track would
     * drop most of it and the other party would hear fragments.
     */
    private val pending = ArrayBlockingQueue<ByteArray>(20)

    private val inFormat = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE)
        .setChannelMask(AudioFormat.CHANNEL_IN_MONO).build()
    private val outFormat = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE)
        .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build()

    fun interceptable(): Boolean = try {
        AudioManager::class.java.getMethod("isPstnCallAudioInterceptable").invoke(am) as Boolean
    } catch (t: Throwable) {
        log("isPstnCallAudioInterceptable: ${cause(t)}")
        false
    }

    /** `full` when both directions can be tapped, else `listen`. */
    fun capability(): String = if (interceptable()) "full" else "listen"

    /** Returns the mode that was started (`full` or `listen`); throws when nothing works. */
    @Synchronized
    fun start(): String {
        if (running) return if (track != null) "full" else "listen"
        var mode = "full"
        try {
            // Test hook: exercise the listen-only path on devices that support interception.
            if (System.getenv("ANDROLINX_LISTEN_ONLY") == "1") throw UnsupportedOperationException("forced by ANDROLINX_LISTEN_ONLY")
            record = AudioManager::class.java.getMethod("getCallDownlinkExtractionAudioRecord", AudioFormat::class.java).invoke(am, inFormat) as AudioRecord
            track = AudioManager::class.java.getMethod("getCallUplinkInjectionAudioTrack", AudioFormat::class.java).invoke(am, outFormat) as AudioTrack
        } catch (t: Throwable) {
            log("call audio interception unavailable (audio mode ${am.mode}): ${cause(t)}")
            release()
            mode = "listen"
            val min = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
            val r = AudioRecord.Builder().setContext(ctx).setAudioSource(VOICE_DOWNLINK).setAudioFormat(inFormat)
                .setBufferSizeInBytes(maxOf(min, CHUNK * 4)).build()
            if (r.state != AudioRecord.STATE_INITIALIZED) {
                r.release()
                throw IllegalStateException("this phone does not expose call audio")
            }
            record = r
        }
        val r = record!!
        try {
            r.startRecording()
            track?.play()
        } catch (t: Throwable) {
            release()
            throw IllegalStateException("call audio could not be started: ${cause(t)}")
        }
        running = true
        if (mode == "full") {
            // Tells the audio system the call is being carried by another
            // device, so the phone's own earpiece and microphone drop out of it.
            // The request is released in stop(), or by the system if we die.
            try {
                am.mode = MODE_CALL_REDIRECT
                redirected = true
            } catch (t: Throwable) {
                log("could not enter call redirect mode: ${cause(t)}")
            }
        }
        if (mode == "full") {
            // The caller's voice is taken after the phone's call volume has
            // been applied; a low setting would make it faint elsewhere.
            runCatching {
                savedVolume = am.getStreamVolume(AudioManager.STREAM_VOICE_CALL)
                am.setStreamVolume(AudioManager.STREAM_VOICE_CALL, am.getStreamMaxVolume(AudioManager.STREAM_VOICE_CALL), 0)
            }.onFailure { savedVolume = -1 }
        }
        pending.clear()
        track?.let { t ->
            thread(name = "uplink", isDaemon = true) {
                var primed = false
                while (running) {
                    // Start (and restart after a gap) with 60 ms in hand.
                    if (!primed) {
                        if (pending.size < 3) {
                            Thread.sleep(5)
                            continue
                        }
                        primed = true
                    }
                    val pcm = pending.poll(100, TimeUnit.MILLISECONDS)
                    if (pcm == null) {
                        primed = false
                        continue
                    }
                    // Blocking: the track sets the pace.
                    if (runCatching { t.write(pcm, 0, pcm.size) }.getOrDefault(-1) < 0) break
                }
            }
        }
        thread(name = "downlink", isDaemon = true) {
            val buf = ByteArray(CHUNK)
            while (running) {
                var got = 0
                while (running && got < buf.size) {
                    val n = r.read(buf, got, buf.size - got)
                    if (n <= 0) break
                    got += n
                }
                if (got < buf.size) break
                onDownlink(buf.copyOf())
            }
        }
        log("call audio started: $mode")
        return mode
    }

    fun uplink(pcm: ByteArray) {
        if (track == null || !running) return
        // When full, the oldest audio goes: late speech is worse than a gap.
        while (!pending.offer(pcm)) pending.poll()
    }

    @Synchronized
    fun stop() {
        if (!running && record == null) return
        running = false
        if (redirected) {
            redirected = false
            runCatching { am.mode = AudioManager.MODE_NORMAL }
        }
        if (savedVolume >= 0) {
            runCatching { am.setStreamVolume(AudioManager.STREAM_VOICE_CALL, savedVolume, 0) }
            savedVolume = -1
        }
        release()
        log("call audio stopped")
    }

    private fun release() {
        runCatching { record?.stop() }
        runCatching { record?.release() }
        runCatching { track?.stop() }
        runCatching { track?.release() }
        record = null
        track = null
    }

    private fun cause(t: Throwable): String = (t.cause ?: t).toString()

    private companion object {
        /** MediaRecorder.AudioSource.VOICE_DOWNLINK */
        const val VOICE_DOWNLINK = 3

        /** AudioManager.MODE_CALL_REDIRECT */
        const val MODE_CALL_REDIRECT = 5
    }
}
