package lu.zakaria.zbwhisper

import java.io.IOException
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URL
import org.json.JSONObject

/**
 * Talks to ZBWhisper on the PC (src-tauri/src/phone.rs). Blocking: call it off the main thread.
 *
 *  - `GET /health`      → `{"state":"ready","modelId":"cohere-transcribe-2"}`
 *  - `POST /transcribe` → a WAV in, `{"text":"…","audioMs":5370,"transcribeMs":553,"modelId":"…"}` out
 *
 * Errors come back as `{"error":"…"}` with a 4xx/5xx status.
 */
class ZbClient(private val address: String, private val key: String) {

    data class Transcript(val text: String, val transcribeMs: Long)

    data class Health(val state: String, val modelId: String)

    fun health(): Health {
        val json = request("GET", "/health", null, readTimeoutMs = 5_000)
        return Health(json.optString("state"), json.optString("modelId"))
    }

    fun transcribe(wav: ByteArray): Transcript {
        // A long dictation can take the PC a few seconds; the default is generous.
        val json = request("POST", "/transcribe", wav, readTimeoutMs = 60_000)
        return Transcript(json.optString("text"), json.optLong("transcribeMs"))
    }

    private fun request(method: String, path: String, body: ByteArray?, readTimeoutMs: Int): JSONObject {
        if (address.isEmpty() || key.isEmpty()) throw IOException("Add the PC's address and key in the ZBWhisper app first.")
        val connection = try {
            URL(address + path).openConnection() as HttpURLConnection
        } catch (e: Exception) {
            throw IOException("That address does not look right: $address")
        }
        try {
            connection.requestMethod = method
            connection.connectTimeout = 5_000
            connection.readTimeout = readTimeoutMs
            connection.setRequestProperty("Authorization", "Bearer $key")
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "audio/wav")
                connection.setFixedLengthStreamingMode(body.size)
                connection.outputStream.use { it.write(body) }
            }
            val status = connection.responseCode
            val stream = if (status in 200..299) connection.inputStream else connection.errorStream
            val text = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
            val json = runCatching { JSONObject(text) }.getOrElse { JSONObject() }
            if (status !in 200..299) {
                throw IOException(json.optString("error").ifEmpty { "The PC answered $status." }.replaceFirstChar { it.uppercase() })
            }
            return json
        } catch (e: SocketTimeoutException) {
            throw IOException("No answer from the PC. Is it on, with Tailscale connected?")
        } catch (e: IOException) {
            // ConnectException and NoRouteToHostException are SocketExceptions.
            if (e is java.net.SocketException || e is java.net.UnknownHostException) {
                throw IOException("Cannot reach the PC. Check Tailscale on both devices, and that Allow my phone is on.")
            }
            throw e
        } finally {
            connection.disconnect()
        }
    }
}
