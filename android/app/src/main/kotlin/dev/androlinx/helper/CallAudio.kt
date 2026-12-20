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
    @Volatile private var redirected = false
    private var redirectMode = MODE_CALL_REDIRECT
    private var modeListener: AudioManager.OnModeChangedListener? = null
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
                redirectMode = am.mode
                log("call redirect mode on (audio mode reads $redirectMode)")
                watchMode()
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

    /**
     * Takes the call away from the phone's earpiece and microphone again.
     * The telephone service sets its own audio mode whenever the calls change
     * (a second call is placed or answered, calls are swapped), which puts the
     * call back on the phone while it is still being carried elsewhere.
     */
    @Synchronized
    fun redirect(why: String, hard: Boolean = false) {
        if (!running || !redirected) return
        try {
            if (hard) {
                // Released and requested: the phone's earpiece comes on in between.
                am.mode = AudioManager.MODE_NORMAL
            }
            // Requested again without releasing it first: that makes ours the
            // latest request, which is the one the audio system follows, and
            // the phone's earpiece does not come on in between.
            am.mode = MODE_CALL_REDIRECT
            log("call redirect mode set again ($why${if (hard) ", released first" else ""})")
        } catch (t: Throwable) {
            log("could not set call redirect mode again: ${cause(t)}")
        }
    }

    @Volatile private var redirectDue = 0L

    /**
     * [redirect], once the calls have stopped changing: a call goes through
     * several states within a moment, and the telephone service settles its
     * own audio shortly after the last of them.
     */
    fun redirectSoon() {
        val first = redirectDue == 0L
        redirectDue = System.currentTimeMillis() + 300
        if (!first) return
        thread(name = "audio-redirect", isDaemon = true) {
            while (true) {
                val wait = redirectDue - System.currentTimeMillis()
                if (wait <= 0) break
                Thread.sleep(wait)
            }
            redirectDue = 0
            redirect("calls changed")
        }
    }

    /**
     * Notices by itself when the audio mode is taken back during the call,
     * for every further call that is placed, answered or swapped, and takes
     * it again at once: the phone is audible for a tenth of a second at most.
     */
    private fun watchMode() {
        // Told at once when the mode changes, where the system allows it …
        if (modeListener == null) {
            runCatching {
                val l = AudioManager.OnModeChangedListener { now ->
                    if (running && redirected && now != redirectMode && now != AudioManager.MODE_NORMAL) redirect("audio mode became $now")
                }
                am.addOnModeChangedListener(java.util.concurrent.Executors.newSingleThreadExecutor(), l)
                modeListener = l
            }.onFailure { log("no audio mode listener: ${cause(it)}") }
        }
        // … and looking ten times a second in any case.
        thread(name = "audio-mode", isDaemon = true) {
            var misses = 0
            while (running && redirected) {
                Thread.sleep(100)
                if (!running || !redirected) break
                val now = runCatching { am.mode }.getOrDefault(redirectMode)
                // NORMAL means the call is over; stop() follows.
                if (now != redirectMode && now != AudioManager.MODE_NORMAL) {
                    misses++
                    // Asking again normally takes effect at once; if it has not
                    // after a few tries, release and request.
                    redirect("audio mode is $now", hard = misses % 5 == 0)
                } else {
                    misses = 0
                }
            }
        }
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
