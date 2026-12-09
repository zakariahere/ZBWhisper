package lu.zakaria.zbwhisper

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.max
import kotlin.math.sqrt

/**
 * Records the microphone at 16 kHz mono 16-bit, the format the PC's speech model wants, so
 * the PC never has to resample. `onLevel` gets a 0..1 loudness about 20 times a second, for
 * the bubble's ring.
 */
class Recorder(private val onLevel: (Float) -> Unit) {

    private var record: AudioRecord? = null
    private var thread: Thread? = null
    private val pcm = ByteArrayOutputStream()

    @Volatile
    private var running = false

    val durationMs: Long
        get() = pcm.size().toLong() / BYTES_PER_MS

    /** Throws if the microphone cannot be opened (no permission, or another app holds it). */
    @SuppressLint("MissingPermission") // The caller checks RECORD_AUDIO first.
    fun start() {
        val minBuffer = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        // VOICE_RECOGNITION is the source tuned for speech recognisers: no heavy processing.
        val audio = AudioRecord(
            MediaRecorder.AudioSource.VOICE_RECOGNITION,
            RATE,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
            max(minBuffer, RATE / 5 * 2), // at least 200 ms
        )
        if (audio.state != AudioRecord.STATE_INITIALIZED) {
            audio.release()
            throw IllegalStateException("The microphone is not available.")
        }
        audio.startRecording()
        record = audio
        running = true
        thread = Thread({ pump(audio) }, "zb-recorder").apply { start() }
    }

    private fun pump(audio: AudioRecord) {
        val chunk = ShortArray(RATE / 20) // 50 ms
        val bytes = ByteBuffer.allocate(chunk.size * 2).order(ByteOrder.LITTLE_ENDIAN)
        while (running) {
            val read = audio.read(chunk, 0, chunk.size)
            if (read <= 0) continue
            bytes.clear()
            var sum = 0.0
            for (i in 0 until read) {
                bytes.putShort(chunk[i])
                sum += chunk[i].toDouble() * chunk[i]
            }
            synchronized(pcm) { pcm.write(bytes.array(), 0, read * 2) }
            // Speech sits around 0.02–0.2 RMS; stretch it so the ring visibly moves.
            val rms = sqrt(sum / read) / Short.MAX_VALUE
            onLevel((rms * 6).coerceIn(0.0, 1.0).toFloat())
            if (durationMs >= MAX_MS) running = false
        }
    }

    /** True once the 10 minute cap is reached; the caller should send what it has. */
    val full: Boolean
        get() = durationMs >= MAX_MS

    /** Stop and return the recording as a WAV file. */
    fun stop(): ByteArray {
        halt()
        return synchronized(pcm) { wav(pcm.toByteArray()) }
    }

    /** Stop and throw the recording away. */
    fun halt() {
        running = false
        thread?.join(1_000)
        thread = null
        record?.let {
            runCatching { it.stop() }
            it.release()
        }
        record = null
    }

    companion object {
        const val RATE = 16_000
        private const val BYTES_PER_MS = RATE * 2 / 1000

        /** The PC accepts up to 25 MB; 10 minutes of 16 kHz 16-bit audio is 19 MB. */
        const val MAX_MS = 10 * 60 * 1000L

        /** A 44-byte RIFF header in front of little-endian 16-bit mono PCM. */
        fun wav(pcm: ByteArray): ByteArray {
            val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN).apply {
                put("RIFF".toByteArray()); putInt(36 + pcm.size); put("WAVE".toByteArray())
                put("fmt ".toByteArray()); putInt(16); putShort(1); putShort(1)
                putInt(RATE); putInt(RATE * 2); putShort(2); putShort(16)
                put("data".toByteArray()); putInt(pcm.size)
            }
            return header.array() + pcm
        }
    }
}
