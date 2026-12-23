package dev.lira.downloads

import java.io.Closeable
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL

/** An answer to a download request. [body] is open until the response is closed. */
class DownloadResponse(
    val status: Int,
    /** For a 206 answer, the byte the body starts at. */
    val rangeStart: Long?,
    /** The whole file's size, when the server said. */
    val totalBytes: Long?,
    val body: InputStream,
    private val onClose: () -> Unit = {},
) : Closeable {
    override fun close() {
        body.close()
        onClose()
    }
}

/** Fetches files over HTTP. Blocking: call on an IO thread. */
fun interface DownloadTransport {
    /** Asks for [url] from byte [fromByte] on; a server that can't resume answers 200 with the whole file. */
    fun open(url: String, headers: Map<String, String>, fromByte: Long): DownloadResponse
}

class HttpDownloadTransport(private val userAgent: String) : DownloadTransport {
    override fun open(url: String, headers: Map<String, String>, fromByte: Long): DownloadResponse {
        val connection = URL(url).openConnection() as HttpURLConnection
        connection.connectTimeout = TIMEOUT_MS
        // A read that stalls this long counts as a lost connection.
        connection.readTimeout = TIMEOUT_MS
        connection.instanceFollowRedirects = true
        connection.setRequestProperty("User-Agent", userAgent)
        // Compressed answers would hide the real file size.
        connection.setRequestProperty("Accept-Encoding", "identity")
        headers.forEach(connection::setRequestProperty)
        if (fromByte > 0) connection.setRequestProperty("Range", "bytes=$fromByte-")

        val status = connection.responseCode
        val length = connection.getHeaderField("Content-Length")?.toLongOrNull()?.takeIf { it >= 0 }
        val range = connection.getHeaderField("Content-Range")?.let(::parseContentRange)
        val body = if (status >= 400) connection.errorStream ?: InputStream.nullInputStream() else connection.inputStream
        return DownloadResponse(
            status = status,
            rangeStart = range?.first,
            totalBytes = if (status == 206) range?.second else length,
            body = body,
            onClose = connection::disconnect,
        )
    }

    private companion object {
        const val TIMEOUT_MS = 30_000
    }
}

/** "bytes 100-999/1000" to (100, 1000); the total is null when the server sends "*". */
internal fun parseContentRange(value: String): Pair<Long, Long?>? {
    val match = Regex("""bytes (\d+)-\d+/(\d+|\*)""").find(value.trim()) ?: return null
    return match.groupValues[1].toLong() to match.groupValues[2].toLongOrNull()
}
