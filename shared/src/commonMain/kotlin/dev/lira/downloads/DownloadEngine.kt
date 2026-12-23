package dev.lira.downloads

import dev.lira.auth.Account
import dev.lira.data.db.DownloadDao
import dev.lira.data.db.QueuedDownload
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import kotlin.time.TimeSource

/** A song being downloaded right now. [totalBytes] is null when the server doesn't say, as with converted songs. */
data class ActiveDownload(val trackId: String, val name: String, val bytes: Long, val totalBytes: Long?)

enum class EngineResult {
    /** Nothing is left to download, apart from songs that failed too often to retry on their own. */
    Finished,

    /** Some songs failed and should be tried again later. */
    RetryLater,
}

/**
 * Downloads an account's queued songs, [PARALLEL] at a time, then their cover art.
 *
 * Each song is written to a `.part` file that a later attempt resumes from, and is renamed to its final name only
 * once its size matches what the server announced. A song that fails goes back in the queue on the next run,
 * until it has failed [MAX_ATTEMPTS] times in a row.
 */
class DownloadEngine(
    private val dao: DownloadDao,
    private val storage: DownloadStorage,
    private val source: DownloadSource,
    private val transport: DownloadTransport,
    private val settings: DownloadSettings,
    private val covers: LocalCovers,
) {
    private val _active = MutableStateFlow<Map<String, ActiveDownload>>(emptyMap())
    val active: StateFlow<Map<String, ActiveDownload>> = _active.asStateFlow()

    private val claim = Mutex()

    suspend fun run(account: Account): EngineResult {
        dao.resetInterrupted(account.serverId, account.userId)
        dao.requeueRetryable(account.serverId, account.userId, MAX_ATTEMPTS)
        val quality = settings.quality.first()
        withContext(Dispatchers.IO) { storage.accountDir(account).mkdirs() }
        try {
            coroutineScope {
                repeat(PARALLEL) {
                    launch {
                        while (true) download(account, claimNext(account) ?: break, quality)
                    }
                }
            }
        } finally {
            _active.value = emptyMap()
        }
        downloadCovers(account)
        return if (hasRetryable(account)) EngineResult.RetryLater else EngineResult.Finished
    }

    /** Whether some failed songs are still to be tried again. */
    suspend fun hasRetryable(account: Account): Boolean = dao.retryableCount(account.serverId, account.userId, MAX_ATTEMPTS) > 0

    private suspend fun claimNext(account: Account): QueuedDownload? = claim.withLock {
        var next = dao.nextQueued(account.serverId, account.userId)
        while (next != null && dao.markDownloading(account.serverId, account.userId, next.trackId) == 0) {
            next = dao.nextQueued(account.serverId, account.userId)
        }
        next
    }

    private suspend fun download(account: Account, song: QueuedDownload, quality: DownloadQuality) {
        val file = storage.songFile(account, song.trackId, quality)
        val part = storage.partFile(file)
        val startedAt = withContext(Dispatchers.IO) { part.length() }
        _active.update { it + (song.trackId to ActiveDownload(song.trackId, song.name, startedAt, null)) }
        try {
            val size = fetch(source.songUrl(song.trackId, quality), part) { bytes, total ->
                _active.update { it + (song.trackId to ActiveDownload(song.trackId, song.name, bytes, total)) }
            }
            moveIntoPlace(part, file)
            if (dao.markDone(account.serverId, account.userId, song.trackId, file.name, size, quality) == 0) {
                // The song was removed from downloads while it downloaded.
                withContext(Dispatchers.IO) { file.delete() }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            val progressed = withContext(Dispatchers.IO) { part.length() } > startedAt
            val failure = (e as? DownloadFailure)?.reason ?: describe(e)
            val attempts = when {
                e is DownloadFailure && !e.retryable -> MAX_ATTEMPTS
                progressed -> 1
                else -> song.attempts + 1
            }
            dao.markFailed(account.serverId, account.userId, song.trackId, attempts, failure)
        } finally {
            _active.update { it - song.trackId }
        }
    }

    /**
     * Downloads [url] into [part], resuming from what it already holds. Returns the file's size once it is complete.
     * [onProgress] gets the bytes written so far and the total, when known.
     */
    private suspend fun fetch(url: String?, part: File, onProgress: (Long, Long?) -> Unit): Long = withContext(Dispatchers.IO) {
        if (url == null) throw DownloadFailure("Signed out.", retryable = true)
        part.parentFile?.mkdirs()
        val offset = part.length()
        transport.open(url, source.headers(), offset).use { response ->
            val resume = resumes(response, part, offset)
            val total = response.totalBytes
            var written = if (resume) offset else 0L
            var lastReport = TimeSource.Monotonic.markNow()
            FileOutputStream(part, resume).use { out ->
                val buffer = ByteArray(BUFFER_BYTES)
                while (true) {
                    ensureActive()
                    val read = response.body.read(buffer)
                    if (read < 0) break
                    out.write(buffer, 0, read)
                    written += read
                    if (lastReport.elapsedNow().inWholeMilliseconds >= PROGRESS_INTERVAL_MS) {
                        onProgress(written, total)
                        lastReport = TimeSource.Monotonic.markNow()
                    }
                }
                out.fd.sync()
            }
            completeSize(part, total)
        }
    }

    /** Whether [response] continues [part] from [offset] rather than sending the whole file; throws when it is unusable. */
    private fun resumes(response: DownloadResponse, part: File, offset: Long): Boolean = when (response.status) {
        206 -> {
            if (response.rangeStart != offset) {
                part.delete()
                throw DownloadFailure("The server sent the wrong part of the file.", retryable = true)
            }
            true
        }
        in 200..299 -> false
        416 -> {
            // The part is already as long as the file, or longer: start over.
            part.delete()
            throw DownloadFailure("The download has to start over.", retryable = true)
        }
        404 -> throw DownloadFailure("The song is no longer on the server.", retryable = false)
        401, 403 -> throw DownloadFailure("The server refused the download.", retryable = true)
        else -> throw DownloadFailure("The server answered ${response.status}.", retryable = true)
    }

    /** The size of the downloaded [part], checked against the announced [total]; throws when it is incomplete. */
    private fun completeSize(part: File, total: Long?): Long {
        val size = part.length()
        if (total != null && size != total) {
            if (size > total) part.delete()
            throw DownloadFailure("The download was cut short.", retryable = true)
        }
        if (size == 0L) {
            part.delete()
            throw DownloadFailure("The server sent an empty file.", retryable = true)
        }
        return size
    }

    /** Replaces [file] with the finished [part]. */
    private suspend fun moveIntoPlace(part: File, file: File) = withContext(Dispatchers.IO) {
        file.delete()
        if (!part.renameTo(file)) throw IOException("Couldn't save the file.")
    }

    /** Cover art is a nice-to-have: one that fails is tried again on the next run. */
    private suspend fun downloadCovers(account: Account) {
        for (key in dao.coverKeys(account.serverId, account.userId)) {
            val file = storage.coverFile(account, key.itemId, key.tag)
            if (withContext(Dispatchers.IO) { file.exists() }) continue
            val part = storage.partFile(file)
            try {
                withContext(Dispatchers.IO) { part.delete() }
                fetch(source.coverUrl(key.itemId, key.tag), part) { _, _ -> }
                moveIntoPlace(part, file)
                covers.added(account, key.itemId, key.tag)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                withContext(Dispatchers.IO) { part.delete() }
            }
        }
    }

    private fun describe(e: Exception): String = when {
        e.message?.contains("ENOSPC") == true -> "Not enough storage."
        e is IOException -> "The connection was lost."
        else -> e.message ?: e::class.simpleName.orEmpty()
    }

    private class DownloadFailure(val reason: String, val retryable: Boolean) : Exception(reason)

    companion object {
        const val PARALLEL = 3
        const val MAX_ATTEMPTS = 8
        private const val BUFFER_BYTES = 64 * 1024
        private const val PROGRESS_INTERVAL_MS = 500L
    }
}
