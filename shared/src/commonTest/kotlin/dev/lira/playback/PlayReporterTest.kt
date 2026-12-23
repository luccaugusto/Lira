package dev.lira.playback

import dev.lira.auth.Account
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import java.io.IOException
import kotlin.test.Test
import kotlin.test.assertEquals

@OptIn(ExperimentalCoroutinesApi::class)
class PlayReporterTest {
    private val account = Account("server", "user")
    private val signedIn = MutableStateFlow<Account?>(account)
    private val online = MutableStateFlow(true)
    private val server = FakePlayReportServer()
    private val dao = FakePlayHistoryDao()

    private fun TestScope.reporter() = PlayReporter(server, PlayHistory(dao, FakePlayHistoryServer()), signedIn, online, backgroundScope)

    /** Starts song "a", pauses it, and plays it to its end. */
    private fun PlayReporter.playToEnd() {
        update("a", positionMs = 0, durationMs = SONG_MS, isPaused = false)
        update("a", positionMs = 1_000, durationMs = SONG_MS, isPaused = true)
        ended(SONG_MS)
    }

    @Test
    fun sendsReportsInOrderWhenOnline() = runTest {
        reporter().playToEnd()
        runCurrent()

        assertEquals(
            listOf(
                PlayReport.Started("a", 0, isPaused = false),
                PlayReport.Progress("a", 1_000, isPaused = true),
                PlayReport.Stopped("a", SONG_MS, SONG_MS),
            ),
            server.sent,
        )
        assertEquals(emptyList(), dao.rows)
    }

    @Test
    fun offlineKeepsAFinishedSongForLaterAndDropsTheRest() = runTest {
        online.value = false

        reporter().playToEnd()
        runCurrent()

        assertEquals(emptyList(), server.sent)
        assertEquals(listOf("a"), dao.rows.map { it.trackId })
    }

    @Test
    fun keepsAFinishedSongTheServerDidNotTake() = runTest {
        server.failing = true

        reporter().playToEnd()
        runCurrent()

        assertEquals(listOf("a"), dao.rows.map { it.trackId })
    }

    @Test
    fun keepsAFinishedSongForTheAccountThatPlayedIt() = runTest {
        val reporter = reporter()
        reporter.playToEnd()
        signedIn.value = Account("server", "other")
        runCurrent()

        assertEquals(emptyList(), server.sent)
        assertEquals(listOf(account), dao.rows.map { Account(it.serverId, it.userId) })
    }

    private companion object {
        const val SONG_MS = 100_000L
    }
}

private class FakePlayReportServer : PlayReportServer {
    val sent = mutableListOf<PlayReport>()
    var failing = false

    override suspend fun send(report: PlayReport) {
        if (failing) throw IOException("offline")
        sent += report
    }
}
