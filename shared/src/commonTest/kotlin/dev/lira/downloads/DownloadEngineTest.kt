package dev.lira.downloads

import dev.lira.auth.Account
import dev.lira.data.db.CoverKey
import dev.lira.data.db.DownloadDao
import dev.lira.data.db.DownloadEntity
import dev.lira.data.db.DownloadState
import dev.lira.data.db.QueuedDownload
import dev.lira.data.db.SettingEntity
import dev.lira.data.db.SettingsDao
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.test.runTest
import java.io.ByteArrayInputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.lang.reflect.Proxy
import java.nio.file.Files
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class DownloadEngineTest {
    private val account = Account("server", "user")
    private val root = Files.createTempDirectory("lira-downloads").toFile()
    private val storage = DownloadStorage(root)
    private val dao = FakeDownloadDao()
    private val server = FakeServer()
    private val covers = LocalCovers(storage)
    private val engine = DownloadEngine(dao, storage, FakeSource(), server, DownloadSettings(FakeSettingsDao()), covers)

    private val song = ByteArray(300_000) { (it % 251).toByte() }

    @AfterTest
    fun cleanUp() {
        root.deleteRecursively()
    }

    @Test
    fun downloadsAQueuedSong() = runTest {
        dao.queue("a")
        server.files["song/a"] = song

        assertEquals(EngineResult.Finished, engine.run(account))

        val row = dao.rows.getValue("a")
        assertEquals(DownloadState.Done, row.state)
        assertEquals(song.size.toLong(), row.sizeBytes)
        assertEquals(DownloadQuality.Original, row.quality)
        assertContentEquals(song, File(storage.accountDir(account), row.fileName!!).readBytes())
        assertFalse(storage.partFile(songFile("a")).exists())
    }

    @Test
    fun resumesFromWhatAnEarlierAttemptLeft() = runTest {
        dao.queue("a")
        server.files["song/a"] = song
        storage.partFile(songFile("a")).apply { parentFile.mkdirs() }.writeBytes(song.copyOf(100_000))

        engine.run(account)

        assertEquals(listOf(100_000L), server.requestedFrom)
        assertContentEquals(song, songFile("a").readBytes())
    }

    @Test
    fun startsOverWhenTheServerCannotResume() = runTest {
        dao.queue("a")
        server.files["song/a"] = song
        server.supportsRanges = false
        storage.partFile(songFile("a")).apply { parentFile.mkdirs() }.writeBytes(ByteArray(50_000) { 7 })

        engine.run(account)

        assertEquals(DownloadState.Done, dao.rows.getValue("a").state)
        assertContentEquals(song, songFile("a").readBytes())
    }

    @Test
    fun aLostConnectionKeepsThePartForTheNextRun() = runTest {
        dao.queue("a")
        server.files["song/a"] = song
        server.dropAfterBytes = 120_000

        assertEquals(EngineResult.RetryLater, engine.run(account))

        val failed = dao.rows.getValue("a")
        assertEquals(DownloadState.Failed, failed.state)
        assertEquals(1, failed.attempts)
        assertEquals(120_000L, storage.partFile(songFile("a")).length())

        server.dropAfterBytes = null
        assertEquals(EngineResult.Finished, engine.run(account))

        assertEquals(DownloadState.Done, dao.rows.getValue("a").state)
        assertContentEquals(song, songFile("a").readBytes())
    }

    @Test
    fun aShortFileIsNotAcceptedAsDone() = runTest {
        dao.queue("a")
        server.files["song/a"] = song
        server.announceBytes = song.size + 10L

        engine.run(account)

        assertEquals(DownloadState.Failed, dao.rows.getValue("a").state)
        assertFalse(songFile("a").exists())
    }

    @Test
    fun attemptsThatGetNowhereCountUpAndStopAtTheLimit() = runTest {
        dao.queue("a")
        server.failWith = IOException("timeout")

        repeat(DownloadEngine.MAX_ATTEMPTS - 1) { assertEquals(EngineResult.RetryLater, engine.run(account)) }
        assertEquals(EngineResult.Finished, engine.run(account))

        assertEquals(DownloadEngine.MAX_ATTEMPTS, dao.rows.getValue("a").attempts)
        assertEquals(DownloadState.Failed, dao.rows.getValue("a").state)
    }

    @Test
    fun aSongGoneFromTheServerIsNotRetried() = runTest {
        dao.queue("a")

        assertEquals(EngineResult.Finished, engine.run(account))

        val row = dao.rows.getValue("a")
        assertEquals(DownloadState.Failed, row.state)
        assertEquals(DownloadEngine.MAX_ATTEMPTS, row.attempts)
    }

    @Test
    fun aSongRemovedWhileDownloadingLeavesNoFile() = runTest {
        dao.queue("a")
        server.files["song/a"] = song
        server.onRequest = { dao.rows.remove("a") }

        engine.run(account)

        assertTrue(storage.songFiles(account).isEmpty())
    }

    @Test
    fun downloadsEveryQueuedSongAndTheirCovers() = runTest {
        val ids = (1..7).map { "s$it" }
        ids.forEach {
            dao.queue(it)
            server.files["song/$it"] = it.encodeToByteArray()
        }
        dao.covers += CoverKey("album", "tag1")
        server.files["cover/album"] = byteArrayOf(1, 2, 3)

        engine.run(account)

        assertTrue(ids.all { dao.rows.getValue(it).state == DownloadState.Done })
        assertContentEquals(byteArrayOf(1, 2, 3), storage.coverFile(account, "album", "tag1").readBytes())
        covers.load(account)
        assertEquals(storage.coverFile(account, "album", "tag1").toURI().toString(), covers.uri("album", "tag1"))
        assertNull(covers.uri("album", "other"))
    }

    private fun songFile(trackId: String) = storage.songFile(account, trackId, DownloadQuality.Original)
}

private class FakeSource : DownloadSource {
    override fun songUrl(trackId: String, quality: DownloadQuality) = "song/$trackId"
    override fun coverUrl(itemId: String, tag: String) = "cover/$itemId"
    override fun headers() = mapOf("Authorization" to "token")
}

/** Serves [files], with or without Range support, and can cut the connection short. */
private class FakeServer : DownloadTransport {
    val files = mutableMapOf<String, ByteArray>()
    var supportsRanges = true
    var dropAfterBytes: Int? = null
    var announceBytes: Long? = null
    var failWith: IOException? = null
    var onRequest: () -> Unit = {}
    val requestedFrom = mutableListOf<Long>()

    override fun open(url: String, headers: Map<String, String>, fromByte: Long): DownloadResponse {
        failWith?.let { throw it }
        onRequest()
        if (fromByte > 0) requestedFrom += fromByte
        val file = files[url] ?: return DownloadResponse(404, null, null, ByteArrayInputStream(ByteArray(0)))
        val total = announceBytes ?: file.size.toLong()
        val partial = supportsRanges && fromByte > 0
        val body = if (partial) file.copyOfRange(fromByte.toInt(), file.size) else file
        val stream: InputStream = dropAfterBytes?.let { DroppingStream(body, it - (if (partial) fromByte.toInt() else 0)) }
            ?: ByteArrayInputStream(body)
        return DownloadResponse(if (partial) 206 else 200, if (partial) fromByte else null, total, stream)
    }
}

private class DroppingStream(bytes: ByteArray, private var left: Int) : ByteArrayInputStream(bytes) {
    override fun read(b: ByteArray, off: Int, len: Int): Int {
        if (left <= 0) throw IOException("connection reset")
        val read = super.read(b, off, minOf(len, left))
        if (read > 0) left -= read
        return read
    }
}

private class FakeSettingsDao : SettingsDao {
    private val values = MutableStateFlow(mapOf<String, String>())
    override fun value(name: String): Flow<String?> = values.map { it[name] }
    override suspend fun set(setting: SettingEntity) {
        values.value += setting.name to setting.value
    }
}

/** Keeps the engine's rows in a map; the queries the engine doesn't use throw. */
private class FakeDownloadDao : DownloadDao by unsupported() {
    val rows = linkedMapOf<String, DownloadEntity>()
    val covers = mutableListOf<CoverKey>()

    fun queue(trackId: String) {
        rows[trackId] = DownloadEntity("server", "user", trackId, DownloadState.Queued, null, null, null, 0, null)
    }

    private fun update(trackId: String, change: (DownloadEntity) -> DownloadEntity): Int {
        val row = rows[trackId] ?: return 0
        rows[trackId] = change(row)
        return 1
    }

    override suspend fun resetInterrupted(serverId: String, userId: String) =
        rows.replaceAll { _, r -> if (r.state == DownloadState.Downloading) r.copy(state = DownloadState.Queued) else r }

    override suspend fun requeueRetryable(serverId: String, userId: String, maxAttempts: Int) =
        rows.replaceAll { _, r -> if (r.state == DownloadState.Failed && r.attempts < maxAttempts) r.copy(state = DownloadState.Queued) else r }

    override suspend fun retryableCount(serverId: String, userId: String, maxAttempts: Int) =
        rows.values.count { it.state == DownloadState.Failed && it.attempts < maxAttempts }

    override suspend fun nextQueued(serverId: String, userId: String) =
        rows.values.firstOrNull { it.state == DownloadState.Queued }?.let { QueuedDownload(it.trackId, "Song ${it.trackId}", it.attempts) }

    override suspend fun markDownloading(serverId: String, userId: String, trackId: String) =
        if (rows[trackId]?.state == DownloadState.Queued) update(trackId) { it.copy(state = DownloadState.Downloading) } else 0

    override suspend fun markDone(serverId: String, userId: String, trackId: String, fileName: String, sizeBytes: Long, quality: DownloadQuality) =
        update(trackId) { it.copy(state = DownloadState.Done, fileName = fileName, sizeBytes = sizeBytes, quality = quality, attempts = 0, failure = null) }

    override suspend fun markFailed(serverId: String, userId: String, trackId: String, attempts: Int, failure: String) {
        update(trackId) { it.copy(state = DownloadState.Failed, attempts = attempts, failure = failure) }
    }

    override suspend fun coverKeys(serverId: String, userId: String) = covers.toList()
}

private fun unsupported(): DownloadDao = Proxy.newProxyInstance(
    DownloadDao::class.java.classLoader,
    arrayOf(DownloadDao::class.java),
) { _, method, _ -> throw UnsupportedOperationException(method.name) } as DownloadDao
